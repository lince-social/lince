mod directory;
pub use directory::*;

#[derive(Debug)]
pub enum Programs {}
#[derive(Debug)]
pub enum ProgramStats {}

impl Programs {
    pub fn set_saved_places(&mut self, _: u8, _: Vec<SavedPlace>) {
        match *self {}
    }
    pub fn locked(&self) -> bool {
        match *self {}
    }
    pub fn set_opening(&mut self, _: crate::opening::Catalog) {
        match *self {}
    }
    pub fn opening_selected<H: lince_stage::host::Host>(
        &self,
        _: &lince_stage::stage::Stage<H>,
    ) -> Vec<crate::opening::Probe> {
        match *self {}
    }
    pub fn reapply_opening<H: lince_stage::host::Host>(
        &mut self,
        _: &mut lince_stage::stage::Stage<H>,
        _: u32,
    ) -> Vec<String> {
        match *self {}
    }
    pub fn capture_surface(&self, _: u32) -> Option<u64> {
        match *self {}
    }
    pub fn stop_capture(&mut self, _: &crate::media::capture::Session) -> bool {
        match *self {}
    }
    pub fn allow_capture(&mut self, _: u64, _: bool) {
        match *self {}
    }
    pub fn sharing(&self) -> Vec<crate::media::capture::Session> {
        match *self {}
    }
    pub fn publish_shared<H: lince_stage::host::Host>(&self, _: &lince_stage::stage::Stage<H>) {
        match *self {}
    }
}

pub fn parse_grants(_: &str) -> Result<(), String> {
    Err("Compositor helpers require Park on Linux".into())
}
