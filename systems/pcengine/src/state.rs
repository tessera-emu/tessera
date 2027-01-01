//! Save states: each part of the console names its fields once, to be
//! written or read.

use tessera_core::{StateError, StateReader, StateWriter};

pub type Done = Result<(), StateError>;

pub enum Io<'a, 'b> {
    Save(&'a mut StateWriter),
    Load(&'a mut StateReader<'b>),
}

impl Io<'_, '_> {
    pub fn loads(&self) -> bool {
        matches!(self, Io::Load(_))
    }

    pub fn u8(&mut self, v: &mut u8) -> Done {
        match self {
            Io::Save(w) => w.u8(*v),
            Io::Load(r) => *v = r.u8()?,
        }
        Ok(())
    }

    pub fn u16(&mut self, v: &mut u16) -> Done {
        match self {
            Io::Save(w) => w.u16(*v),
            Io::Load(r) => *v = r.u16()?,
        }
        Ok(())
    }

    pub fn u32(&mut self, v: &mut u32) -> Done {
        match self {
            Io::Save(w) => w.u32(*v),
            Io::Load(r) => *v = r.u32()?,
        }
        Ok(())
    }

    pub fn u64(&mut self, v: &mut u64) -> Done {
        match self {
            Io::Save(w) => w.u64(*v),
            Io::Load(r) => *v = r.u64()?,
        }
        Ok(())
    }

    pub fn f64(&mut self, v: &mut f64) -> Done {
        let mut bits = v.to_bits();
        self.u64(&mut bits)?;
        *v = f64::from_bits(bits);
        Ok(())
    }

    pub fn i32(&mut self, v: &mut i32) -> Done {
        let mut bits = *v as u32;
        self.u32(&mut bits)?;
        *v = bits as i32;
        Ok(())
    }

    pub fn f32(&mut self, v: &mut f32) -> Done {
        let mut bits = v.to_bits();
        self.u32(&mut bits)?;
        *v = f32::from_bits(bits);
        Ok(())
    }

    pub fn bool(&mut self, v: &mut bool) -> Done {
        let mut bit = u8::from(*v);
        self.u8(&mut bit)?;
        *v = bit != 0;
        Ok(())
    }

    /// A number that counts places, no more than `most`.
    pub fn place(&mut self, v: &mut usize, most: usize) -> Done {
        let mut n = *v as u32;
        self.u32(&mut n)?;
        *v = (n as usize).min(most);
        Ok(())
    }

    pub fn bytes(&mut self, v: &mut [u8]) -> Done {
        match self {
            Io::Save(w) => w.bytes(v),
            Io::Load(r) => r.bytes_into(v)?,
        }
        Ok(())
    }

    /// Bytes, no more than `most`.
    pub fn list(&mut self, v: &mut Vec<u8>, most: usize) -> Done {
        let mut n = v.len();
        self.place(&mut n, most)?;
        v.resize(n, 0);
        self.bytes(v)
    }

    pub fn words(&mut self, v: &mut [u16]) -> Done {
        v.iter_mut().try_for_each(|v| self.u16(v))
    }

    /// A clock or a dot, or one that never comes. Those long past count on
    /// down, and are as good as this far.
    pub fn when(&mut self, v: &mut i32) -> Done {
        let near = |v: i32| match v {
            i32::MAX => v,
            _ => v.clamp(-0x10_0000, 0x10_0000),
        };
        *v = near(*v);
        self.i32(v)?;
        *v = near(*v);
        Ok(())
    }

    pub fn maybe(&mut self, v: &mut Option<i32>) -> Done {
        let (mut some, mut n) = (v.is_some(), v.unwrap_or(0));
        self.bool(&mut some)?;
        self.when(&mut n)?;
        *v = some.then_some(n);
        Ok(())
    }

    /// One of a few values, by its place among them.
    pub fn one_of<T: Copy + PartialEq>(&mut self, v: &mut T, all: &[T]) -> Done {
        let mut i = all.iter().position(|a| a == v).unwrap_or(0) as u8;
        self.u8(&mut i)?;
        *v = *all.get(usize::from(i)).unwrap_or(&all[0]);
        Ok(())
    }
}
