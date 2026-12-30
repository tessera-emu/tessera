//! A Sega CD game as it is started and played: the game's discs, the BIOS
//! files that have been found, and the console with its drive once the
//! one BIOS the game needs is there.
//!
//! A disc starts only on a console of its own region, with that region's
//! BIOS, so the console can't be built until that file has come. Until
//! then this shows nothing and says what is missing.

use tessera_core::{BiosFile, CheatFormat, Disc, Framebuffer, InputState, MemoryRegion, SettingDef, StateError, StateReader, StateWriter, System, SystemInfo};

use crate::console::{Genesis, Region};
use crate::{AUDIO_RATE_PAL, FRAME_RATE_PAL, SEGA_CD_BIOS, SEGA_CD_BIOS_SIZE, SEGA_CD_INFO, SEGA_CD_SETTINGS};

/// Frames the drive stays empty when the disc is changed: long enough for
/// the BIOS to see that one went.
const LID_OPEN: u16 = 90;
/// The picture before the console is there: nothing, at its size.
const BLANK: (u32, u32) = (320, 224);

pub struct SegaCd {
    /// By region, in the order of [`SEGA_CD_BIOS`].
    bios: [Option<Vec<u8>>; 3],
    /// The game's discs. The one in the drive is out of here.
    discs: Vec<Option<Box<dyn Disc>>>,
    names: Vec<String>,
    /// The disc that is in the drive, or is going in; and which is in it
    /// now, none while the lid is open.
    current: usize,
    in_drive: Option<usize>,
    lid_open: u16,
    /// The region the disc is for, and the one chosen.
    of_disc: Region,
    choice: Region,
    /// What has been set and saved, for a console built later.
    set: Vec<(String, String)>,
    save: Option<Vec<u8>>,
    machine: Option<Genesis>,
    blank: Framebuffer,
}

impl SegaCd {
    /// A game on `discs`, named `names`, starting with `first`. `region`
    /// is the one its consoles are of; `Auto` if the disc doesn't say.
    /// With no discs, the console of `region` with its drive empty: the
    /// BIOS's own CD player, and its page for the saves.
    pub fn new(discs: Vec<Box<dyn Disc>>, names: Vec<String>, first: usize, region: Region) -> SegaCd {
        SegaCd {
            bios: [None, None, None],
            discs: discs.into_iter().map(Some).collect(),
            names,
            current: first,
            in_drive: None,
            lid_open: 0,
            of_disc: region,
            choice: Region::Auto,
            set: Vec::new(),
            save: None,
            machine: None,
            blank: Framebuffer::new(BLANK.0, BLANK.1),
        }
    }

    /// The console the game is played on.
    pub fn region(&self) -> Region {
        match (self.choice, self.of_disc) {
            (Region::Auto, Region::Auto) => Region::Americas,
            (Region::Auto, of_disc) => of_disc,
            (choice, _) => choice,
        }
    }

    fn bios_index(region: Region) -> usize {
        match region {
            Region::Europe => 1,
            Region::Japan => 2,
            _ => 0,
        }
    }

    /// Build the console, if its BIOS is here and it isn't built.
    fn start(&mut self) {
        if self.machine.is_some() {
            return;
        }
        let region = self.region();
        let Some(bios) = &self.bios[Self::bios_index(region)] else { return };
        let Ok(mut machine) = Genesis::sega_cd(bios, region) else { return };
        for (key, value) in &self.set {
            let _ = machine.apply_setting(key, value);
        }
        if let Some(save) = &self.save {
            let _ = machine.load_battery_save(save);
        }
        self.machine = Some(machine);
        self.seat();
    }

    /// The console is taken away, with its disc and its saves kept.
    fn stop(&mut self) {
        if let Some(mut machine) = self.machine.take() {
            if let Some(i) = self.in_drive.take() {
                self.discs[i] = machine.insert_disc(None);
            }
            self.save = machine.battery_save();
        }
    }

    /// Put in the drive what should be there: the current disc, or none
    /// while the lid is open.
    fn seat(&mut self) {
        let Some(machine) = &mut self.machine else { return };
        let wanted = (self.lid_open == 0 && self.current < self.discs.len()).then_some(self.current);
        if self.in_drive == wanted {
            return;
        }
        if let Some(i) = self.in_drive.take() {
            self.discs[i] = machine.open_lid();
        }
        if let Some(i) = wanted {
            machine.insert_disc(self.discs[i].take());
            self.in_drive = Some(i);
        }
    }
}

impl System for SegaCd {
    fn info(&self) -> SystemInfo {
        match &self.machine {
            Some(machine) => machine.info(),
            None if self.region() == Region::Europe => SystemInfo { frame_rate: FRAME_RATE_PAL, audio_sample_rate: AUDIO_RATE_PAL, ..SEGA_CD_INFO },
            None => SEGA_CD_INFO,
        }
    }

    fn run_frame(&mut self, input: &InputState) {
        self.run_frame_with(&[Some(*input)]);
    }

    fn run_frame_with(&mut self, inputs: &[Option<InputState>]) {
        if self.lid_open != 0 {
            self.lid_open -= 1;
            self.seat();
        }
        if let Some(machine) = &mut self.machine {
            machine.run_frame_with(inputs);
        }
    }

    fn light_gun(&self) -> bool {
        self.machine.as_ref().is_some_and(|m| m.light_gun())
    }

    fn own_pointer(&self) -> bool {
        self.machine.as_ref().is_some_and(|m| m.own_pointer())
    }

    fn framebuffer(&self) -> &Framebuffer {
        self.machine.as_ref().map_or(&self.blank, |m| m.framebuffer())
    }

    fn pixel_aspect(&self) -> f32 {
        self.machine.as_ref().map_or(SEGA_CD_INFO.pixel_aspect, |m| m.pixel_aspect())
    }

    fn drain_audio(&mut self, out: &mut Vec<f32>) {
        if let Some(machine) = &mut self.machine {
            machine.drain_audio(out);
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        let Some(machine) = &self.machine else { return };
        w.section(*b"SGCD", 1);
        w.u8(self.current as u8);
        w.u16(self.lid_open);
        machine.save_state(w);
    }

    fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        if self.machine.is_none() {
            return Err(StateError::NotYet);
        }
        let version = r.section(*b"SGCD")?;
        if version != 1 {
            return Err(StateError::UnsupportedVersion { section: *b"SGCD", version });
        }
        let current = usize::from(r.u8()?);
        let lid_open = r.u16()?.min(LID_OPEN);
        if current >= self.discs.len().max(1) {
            return Err(StateError::UnexpectedEof);
        }
        // The disc first: putting one in starts the drive over, and the
        // state then says where the drive was.
        self.current = current;
        self.lid_open = lid_open;
        self.seat();
        match &mut self.machine {
            Some(machine) => machine.load_state(r),
            None => Err(StateError::NotYet),
        }
    }

    fn reset(&mut self) {
        if let Some(machine) = &mut self.machine {
            machine.reset();
        }
    }

    fn soft_reset(&mut self) {
        if let Some(machine) = &mut self.machine {
            machine.soft_reset();
        }
    }

    fn diagnostics(&self) -> Vec<String> {
        self.machine.as_ref().map_or_else(Vec::new, |m| m.diagnostics())
    }

    fn battery_save(&self) -> Option<Vec<u8>> {
        match &self.machine {
            Some(machine) => machine.battery_save(),
            None => self.save.clone(),
        }
    }

    fn load_battery_save(&mut self, data: &[u8]) -> Result<(), String> {
        self.save = Some(data.to_vec());
        match &mut self.machine {
            Some(machine) => machine.load_battery_save(data),
            None => Ok(()),
        }
    }

    fn memory_regions(&self) -> Vec<MemoryRegion> {
        self.machine.as_ref().map_or_else(Vec::new, |m| m.memory_regions())
    }

    fn read_memory(&self, region: &str, offset: usize, buf: &mut [u8]) -> bool {
        self.machine.as_ref().is_some_and(|m| m.read_memory(region, offset, buf))
    }

    fn write_memory(&mut self, region: &str, offset: usize, data: &[u8]) -> bool {
        self.machine.as_mut().is_some_and(|m| m.write_memory(region, offset, data))
    }

    fn cheat_formats(&self) -> &'static [CheatFormat] {
        self.machine.as_ref().map_or(&[], |m| m.cheat_formats())
    }

    fn check_cheat(&self, code: &str) -> Result<(), String> {
        match &self.machine {
            Some(machine) => machine.check_cheat(code),
            None => Err("The game hasn't started".into()),
        }
    }

    fn set_cheats(&mut self, codes: &[String]) -> Result<(), String> {
        match &mut self.machine {
            Some(machine) => machine.set_cheats(codes),
            None => Ok(()),
        }
    }

    fn settings(&self) -> &'static [SettingDef] {
        SEGA_CD_SETTINGS
    }

    fn apply_setting(&mut self, key: &str, value: &str) -> Result<(), String> {
        if !SEGA_CD_SETTINGS.iter().any(|s| s.key == key) {
            return Err(format!("unknown setting {key:?}"));
        }
        if key == "region" {
            let choice = match value {
                "auto" => Region::Auto,
                "americas" => Region::Americas,
                "japan" => Region::Japan,
                "europe" => Region::Europe,
                _ => return Err(format!("no region {value:?}")),
            };
            let was = self.region();
            self.choice = choice;
            // Another region is another console, with another BIOS.
            if self.region() != was {
                self.stop();
                self.start();
            }
            return Ok(());
        }
        if let Some(machine) = &mut self.machine {
            machine.apply_setting(key, value)?;
        }
        self.set.retain(|(k, _)| k != key);
        self.set.push((key.to_string(), value.to_string()));
        Ok(())
    }

    fn bios_files(&self) -> &'static [BiosFile] {
        SEGA_CD_BIOS
    }

    fn load_bios(&mut self, file_name: &str, data: &[u8]) -> Result<(), String> {
        let i = SEGA_CD_BIOS.iter().position(|b| b.file_name == file_name).ok_or_else(|| format!("{file_name} isn't a Sega CD BIOS"))?;
        if data.len() != SEGA_CD_BIOS_SIZE {
            return Err(format!("a Sega CD BIOS is {} KB; this is {} bytes", SEGA_CD_BIOS_SIZE / 1024, data.len()));
        }
        self.bios[i] = Some(data.to_vec());
        self.start();
        Ok(())
    }

    fn missing_firmware(&self) -> Option<&'static str> {
        if self.machine.is_some() {
            return None;
        }
        Some(match self.region() {
            Region::Europe => "the Mega-CD BIOS for Europe",
            Region::Japan => "the Mega-CD BIOS for Japan",
            _ => "the Sega CD BIOS for the USA",
        })
    }

    fn discs(&self) -> Vec<String> {
        if self.names.len() > 1 { self.names.clone() } else { Vec::new() }
    }

    fn current_disc(&self) -> usize {
        self.current
    }

    /// The lid opens, the disc comes out, and a moment later it closes on
    /// disc `i`.
    fn change_disc(&mut self, i: usize) -> Result<(), String> {
        if i >= self.discs.len() {
            return Err(format!("there's no disc {}", i + 1));
        }
        self.current = i;
        if self.machine.is_some() {
            self.lid_open = LID_OPEN;
            self.seat();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cd::Made;

    fn bios() -> Vec<u8> {
        crate::console::tests::bios()
    }

    fn game(discs: usize, region: Region) -> SegaCd {
        let made = (0..discs).map(|_| Box::new(Made::new()) as Box<dyn Disc>).collect();
        SegaCd::new(made, (1..=discs).map(|i| format!("Disc {i}")).collect(), 0, region)
    }

    #[test]
    fn it_waits_for_the_bios_of_the_discs_region() {
        let mut cd = game(1, Region::Japan);
        assert_eq!((cd.missing_firmware(), cd.info().id), (Some("the Mega-CD BIOS for Japan"), "segacd"));
        cd.run_frame(&InputState::default());
        assert_eq!((cd.framebuffer().width, cd.battery_save()), (320, None));
        // Another region's is kept, and starts nothing.
        cd.load_bios("bios_CD_U.bin", &bios()).unwrap();
        assert!(cd.missing_firmware().is_some());
        assert!(cd.load_bios("bios_CD_J.bin", &[0; 16]).is_err());
        cd.load_bios("bios_CD_J.bin", &bios()).unwrap();
        assert_eq!((cd.missing_firmware(), cd.in_drive), (None, Some(0)));
        // Chosen, the other console is built in its place.
        cd.apply_setting("region", "americas").unwrap();
        assert_eq!((cd.missing_firmware(), cd.in_drive, cd.region()), (None, Some(0), Region::Americas));
        cd.apply_setting("region", "europe").unwrap();
        assert_eq!((cd.missing_firmware(), cd.in_drive), (Some("the Mega-CD BIOS for Europe"), None));
        assert!(cd.discs[0].is_some());
        assert!(cd.apply_setting("boot_rom", "true").is_err());
    }

    #[test]
    fn saves_and_settings_wait_for_the_console() {
        let mut cd = game(1, Region::Americas);
        let mut save = vec![0x5A; crate::cd::BACKUP + crate::cd::MORE];
        cd.load_battery_save(&save).unwrap();
        cd.apply_setting("controllers", "three").unwrap();
        assert_eq!(cd.battery_save().as_deref(), Some(&save[..]));
        cd.load_bios("bios_CD_U.bin", &bios()).unwrap();
        assert_eq!(cd.battery_save().as_deref(), Some(&save[..]));
        // And go with it to another region's.
        save[0] = 1;
        cd.load_battery_save(&save).unwrap();
        cd.load_bios("bios_CD_J.bin", &bios()).unwrap();
        cd.apply_setting("region", "japan").unwrap();
        assert_eq!(cd.battery_save().as_deref(), Some(&save[..]));
    }

    #[test]
    fn a_disc_is_changed_with_the_lid_open_for_a_while_and_a_state_knows_which() {
        let mut cd = game(2, Region::Americas);
        assert_eq!((cd.discs(), cd.current_disc()), (vec!["Disc 1".to_string(), "Disc 2".to_string()], 0));
        cd.load_bios("bios_CD_U.bin", &bios()).unwrap();
        let mut first = StateWriter::new();
        cd.save_state(&mut first);
        let first = first.into_bytes();
        cd.change_disc(1).unwrap();
        assert_eq!((cd.current_disc(), cd.in_drive), (1, None));
        assert!(cd.discs.iter().all(Option::is_some));
        assert!(cd.diagnostics().iter().any(|l| l.ends_with("drive open")), "{:?}", cd.diagnostics());
        let mut open = StateWriter::new();
        cd.save_state(&mut open);
        for _ in 0..LID_OPEN {
            cd.run_frame(&InputState::default());
        }
        assert_eq!((cd.in_drive, cd.discs[1].is_none()), (Some(1), true));
        assert!(cd.change_disc(2).is_err());
        // Back to the first disc, and to the open lid.
        cd.load_state(&mut StateReader::new(&first)).unwrap();
        assert_eq!((cd.current_disc(), cd.in_drive), (0, Some(0)));
        cd.load_state(&mut StateReader::new(&open.into_bytes())).unwrap();
        assert_eq!((cd.current_disc(), cd.in_drive, cd.lid_open), (1, None, LID_OPEN));
        // A game of one disc has no discs to choose from.
        assert!(game(1, Region::Auto).discs().is_empty());
    }

    #[test]
    fn with_no_disc_the_bios_starts_by_itself() {
        let mut cd = game(0, Region::Japan);
        assert_eq!(cd.missing_firmware(), Some("the Mega-CD BIOS for Japan"));
        cd.load_bios("bios_CD_J.bin", &bios()).unwrap();
        cd.run_frame(&InputState::default());
        assert_eq!((cd.missing_firmware(), cd.in_drive, cd.region()), (None, None, Region::Japan));
        assert!(cd.diagnostics().iter().any(|l| l.ends_with("drive no disc")), "{:?}", cd.diagnostics());
        let mut w = StateWriter::new();
        cd.save_state(&mut w);
        cd.load_state(&mut StateReader::new(&w.into_bytes())).unwrap();
        assert!(cd.change_disc(0).is_err());
    }
}
