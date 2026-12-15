
/// The display fixture uses the same prepared binding and owner as the
/// controller benchmark. Only the completed pose crosses to presentation.
pub struct VisibleHinges(Vec<Role>);

impl VisibleHinges {
    pub fn new(bytes:&[u8], enabled:bool, count:usize) -> Result<Self,String> {
        let path = if enabled { Path::Prepared } else { Path::Passive };
        Ok(Self(owners(bytes,path,count)?))
    }

    pub fn step(&mut self, at:u64) -> Result<[f64;3],String> {
        for role in &mut self.0 { role.decide(at)?; }
        let mut pose = [0.;3];
        for (i,role) in self.0.iter_mut().enumerate() {
            role.advance()?;
            if role.skipped != 0 || role.duplicate != 0 || role.refused != 0 {
                return Err("Visible hinge departed from its decision cadence".into());
            }
            let angle = role.owner.plant.state()[0];
            if i>=3 && angle!=pose[i%3] {
                return Err("Identical targets diverged across independent owners".into());
            }
            pose[i%3] = angle;
        }
        Ok(pose)
    }

    pub fn close(&mut self) -> Result<u64,String> {
        let mut writes = 0;
        for role in &mut self.0 {
            writes += role.owner.writes;
            role.release()?;
        }
        Ok(writes)
    }
}
