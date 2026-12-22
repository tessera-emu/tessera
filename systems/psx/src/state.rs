//! Save states: every part of the machine, written and read field by field
//! from one list per struct ([`fields!`]), so saving and loading can't
//! drift apart. The BIOS and the disc aren't in a state; the BIOS is the
//! player's and the disc is the game.

use std::collections::VecDeque;
use tessera_core::{StateError, StateReader, StateWriter};

/// Something a state holds.
pub trait Field {
    fn put(&self, w: &mut StateWriter);
    fn take(&mut self, r: &mut StateReader) -> Result<(), StateError>;
}

/// [`Field`] for a struct: its fields, in order, each a [`Field`].
macro_rules! fields {
    ($ty:ty { $($f:tt),* $(,)? }) => {
        impl $crate::state::Field for $ty {
            fn put(&self, w: &mut tessera_core::StateWriter) {
                $( $crate::state::Field::put(&self.$f, w); )*
            }
            fn take(&mut self, r: &mut tessera_core::StateReader) -> Result<(), tessera_core::StateError> {
                $( $crate::state::Field::take(&mut self.$f, r)?; )*
                Ok(())
            }
        }
    };
}
pub(crate) use fields;

macro_rules! number {
    ($($t:ty: $w:ident $r:ident $as:ty),*) => {$(
        impl Field for $t {
            fn put(&self, w: &mut StateWriter) {
                w.$w(*self as $as);
            }
            fn take(&mut self, r: &mut StateReader) -> Result<(), StateError> {
                *self = r.$r()? as $t;
                Ok(())
            }
        }
    )*};
}
number!(u8: u8 u8 u8, u16: u16 u16 u16, u32: u32 u32 u32, u64: u64 u64 u64, i16: u16 u16 u16, i32: u32 u32 u32,
    usize: u64 u64 u64);

impl Field for bool {
    fn put(&self, w: &mut StateWriter) {
        w.bool(*self);
    }
    fn take(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        *self = r.bool()?;
        Ok(())
    }
}

impl<T: Field, const N: usize> Field for [T; N] {
    fn put(&self, w: &mut StateWriter) {
        self.iter().for_each(|x| x.put(w));
    }
    fn take(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.iter_mut().try_for_each(|x| x.take(r))
    }
}

impl<T: Field + ?Sized> Field for Box<T> {
    fn put(&self, w: &mut StateWriter) {
        (**self).put(w);
    }
    fn take(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        (**self).take(r)
    }
}

/// Memory: the bytes as they are. A state of another size doesn't load.
impl Field for [u8] {
    fn put(&self, w: &mut StateWriter) {
        w.blob(self);
    }
    fn take(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let data = r.blob()?;
        if data.len() != self.len() {
            return Err(StateError::UnexpectedEof);
        }
        self.copy_from_slice(data);
        Ok(())
    }
}

/// VRAM: halfwords, little-endian.
impl Field for [u16] {
    fn put(&self, w: &mut StateWriter) {
        w.u32(self.len() as u32 * 2);
        for chunk in self.chunks(256) {
            let mut bytes = [0; 512];
            for (b, h) in bytes.as_chunks_mut::<2>().0.iter_mut().zip(chunk) {
                *b = h.to_le_bytes();
            }
            w.bytes(&bytes[..chunk.len() * 2]);
        }
    }
    fn take(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let data = r.blob()?;
        if data.len() != self.len() * 2 {
            return Err(StateError::UnexpectedEof);
        }
        for (h, b) in self.iter_mut().zip(data.chunks(2)) {
            *h = u16::from_le_bytes([b[0], b[1]]);
        }
        Ok(())
    }
}

impl<T: Field + Default> Field for Vec<T> {
    fn put(&self, w: &mut StateWriter) {
        w.u32(self.len() as u32);
        self.iter().for_each(|x| x.put(w));
    }
    fn take(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let n = r.u32()? as usize;
        self.clear();
        for _ in 0..n {
            let mut x = T::default();
            x.take(r)?;
            self.push(x);
        }
        Ok(())
    }
}

impl<T: Field + Default> Field for VecDeque<T> {
    fn put(&self, w: &mut StateWriter) {
        w.u32(self.len() as u32);
        self.iter().for_each(|x| x.put(w));
    }
    fn take(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let n = r.u32()? as usize;
        self.clear();
        for _ in 0..n {
            let mut x = T::default();
            x.take(r)?;
            self.push_back(x);
        }
        Ok(())
    }
}

impl<T: Field + Default> Field for Option<T> {
    fn put(&self, w: &mut StateWriter) {
        w.bool(self.is_some());
        if let Some(x) = self {
            x.put(w);
        }
    }
    fn take(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        *self = if r.bool()? {
            let mut x = T::default();
            x.take(r)?;
            Some(x)
        } else {
            None
        };
        Ok(())
    }
}

impl<A: Field, B: Field> Field for (A, B) {
    fn put(&self, w: &mut StateWriter) {
        self.0.put(w);
        self.1.put(w);
    }
    fn take(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.0.take(r)?;
        self.1.take(r)
    }
}

impl<A: Field, B: Field, C: Field> Field for (A, B, C) {
    fn put(&self, w: &mut StateWriter) {
        self.0.put(w);
        self.1.put(w);
        self.2.put(w);
    }
    fn take(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.0.take(r)?;
        self.1.take(r)?;
        self.2.take(r)
    }
}

// The CPU, from tessera-cpu.
use tessera_cpu::mips::{Cop0, Cpu, Delay};
fields!(Delay { slot, take, target });
fields!(Cop0 {
    bpc,
    bda,
    tar,
    dcic,
    bad_vaddr,
    bdam,
    bpcm,
    sr,
    cause,
    epc
});
fields!(Cpu {
    regs,
    hi,
    lo,
    pc,
    delay,
    load,
    cop0,
    cycles,
    hilo_ready,
    gte_ready
});
