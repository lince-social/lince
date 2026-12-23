//! Freeze the locally selected provider, then check its bytes again
//! on the background worker before starting the confined invocation.
use super::*;
use lince_worker::tool::Adapter;
use std::path::PathBuf;
pub(in crate::driver::ailuros_project) struct External {
    pub adapter: &'static Adapter,
    program: known::Program,
    digest: String,
    pins: Option<Pins>,
    shim: PathBuf,
}
impl External {
    pub fn select(w: &mut World, id: &str) -> Result<Self, String> {
        let adapter = lince_worker::tool::adapter(id)
            .ok_or_else(|| format!("No reviewed adapter for {id}."))?;
        let providers = Providers::of(w);
        let tool = adapter.program;
        providers.admits(tool)?;
        let p = providers.get(tool);
        let version = p.version.ok_or("Select the program version in Tools.")?;
        let version = version.trim();
        if !adapter.reviewed.contains(&version) {
            return Err(format!(
                "{tool} {version} falls outside the reviewed versions."
            ));
        }
        let path = experiment_worker::program_of(
            w,
            p.source.as_deref().ok_or("Select the provider in Tools.")?,
        )?;
        if path.file_name().and_then(|n| n.to_str()) != Some(tool) {
            return Err(format!("Select the {tool} program."));
        }
        if matches!(tool, "iverilog" | "vvp") && p.pins.as_ref().and_then(Pins::icarus).is_none() {
            return Err(format!("Run the {tool} self-test to verify its Icarus helpers."));
        }
        Ok(Self {
            adapter,
            program: known::Program {
                path,
                version: version.into(),
            },
            digest: p.digest.ok_or("Verify the installation first.")?,
            pins: p.pins,
            shim: w
                .ext::<experiment_worker::ConfiningShim>()
                .ok_or("Confined worker unavailable on this installation.")?
                .0
                .clone(),
        })
    }
    #[cfg(test)]
    pub(in crate::driver::ailuros_project) fn icarus_reference(id: &str) -> Self {
        assert!(matches!(id, "icarus.compile" | "icarus.simulate" | "icarus.elaborate"));
        let version = std::env::var("LINCE_ICARUS_VERSION").expect("Icarus package version");
        Self::reference(id, PathBuf::from("/usr/bin"), version)
    }

    #[cfg(test)]
    pub(in crate::driver::ailuros_project) fn reference(
        id: &str,
        bin: PathBuf,
        version: String,
    ) -> Self {
        let adapter = lince_worker::tool::adapter(id).unwrap();
        assert!(adapter.reviewed.contains(&version.as_str()));
        let path = bin.join(adapter.program);
        let digest = blake3::hash(&std::fs::read(&path).unwrap()).to_hex().to_string();
        let shim = std::env::var_os("LINCE_BOUNDED_WORKER").expect("bounded worker").into();
        let pins = matches!(adapter.program, "iverilog" | "vvp")
            .then(|| Pins::capture(&path, &digest).unwrap());
        Self { adapter, program: known::Program { path, version }, digest, pins, shim }
    }

    #[cfg(test)]
    pub(in crate::driver::ailuros_project) fn fpga_reference(id: &str) -> Self {
        let (location, version) = match id {
            "yosys.synthesize" => ("LINCE_YOSYS_BIN", "0.62"),
            "nextpnr.ice40" => ("LINCE_NEXTPNR_BIN", "0.10"),
            "icepack.bitstream" => ("LINCE_ICEPACK_BIN", "f31c39cc2eadd0ab7f29f34becba1348ae9f8721"),
            _ => panic!("unexpected FPGA stage {id}"),
        };
        let bin = PathBuf::from(std::env::var_os(location).expect(location));
        Self::reference(id, bin, version.into())
    }

    #[cfg(test)]
    pub(in crate::driver::ailuros_project) fn check_fpga(&self) -> Result<String, String> {
        let test = match self.adapter.id {
            "yosys.synthesize" => known::Known::Yosys(self.program.clone()),
            "nextpnr.ice40" => known::Known::Route(self.program.clone()),
            "icepack.bitstream" => known::Known::Pack(self.program.clone()),
            _ => return Err("Select a synthesis, routing or conversion tool.".into()),
        };
        self.fingerprint()?;
        test.run(&self.shim)
    }

    pub fn pin(&self) -> String {
        let helpers = self.pins.as_ref().and_then(Pins::icarus)
            .map(|digest| format!(" · Icarus helpers BLAKE3 {digest}"))
            .unwrap_or_default();
        format!(
            "{} · {} {} · BLAKE3 {}{helpers} · {}",
            self.adapter.id,
            self.adapter.program,
            self.program.version,
            self.digest,
            self.adapter.words()
        )
    }
    pub fn fingerprint(&self) -> Result<String, String> {
        if let Some(pins) = &self.pins
            && pins.icarus().is_some()
        {
            pins.verify(&self.program.path)?;
        }
        experiment_worker::verify_program(&self.program.path, &self.digest)
    }
    pub fn run(
        &self,
        inputs: Vec<(&'static str, Vec<u8>)>,
        choices: BTreeMap<&'static str, &str>,
    ) -> Result<BTreeMap<String, Vec<u8>>, String> {
        self.fingerprint()?;
        known::confined(self.adapter.id, inputs, choices, &self.program, &self.shim)
    }
}

impl External {
    /// The technology file set in the selected installation. File names,
    /// lengths and bytes enter the digest in sorted order without host paths.
    pub fn ice40_library(&self) -> Result<String, String> {
        use std::{fs, io::Read};
        if self.adapter.id != "yosys.synthesize" {
            return Err("Select the iCE40 Yosys installation.".into());
        }
        let file = fs::canonicalize(&self.program.path).map_err(|e| e.to_string())?;
        let dir = file
            .parent()
            .and_then(std::path::Path::parent)
            .ok_or("No program prefix.")?
            .join("share/yosys/ice40");
        if !dir.join("cells_sim.v").is_file()
            || fs::canonicalize(&dir).map_err(|e| e.to_string())? != dir
        {
            return Err("Choose an installation with its own iCE40 cell library.".into());
        }
        let mut names = vec![];
        for item in fs::read_dir(&dir).map_err(|e| e.to_string())? {
            let item = item.map_err(|e| e.to_string())?;
            if !item.file_type().map_err(|e| e.to_string())?.is_file() || names.len() >= 512 {
                return Err(
                    "Review the iCE40 library contents before claiming an independent build."
                        .into(),
                );
            }
            names.push(
                item.file_name()
                    .into_string()
                    .map_err(|_| "Use named library files.")?,
            )
        }
        names.sort();
        let mut bytes = Vec::new();
        for name in names {
            let data = fs::File::open(dir.join(&name)).map_err(|e| e.to_string())?;
            bytes.extend_from_slice(&(name.len() as u64).to_le_bytes());
            bytes.extend_from_slice(name.as_bytes());
            bytes.extend_from_slice(
                &data
                    .metadata()
                    .map_err(|e| e.to_string())?
                    .len()
                    .to_le_bytes(),
            );
            data.take(32 * 1024 * 1024 + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| e.to_string())?;
            if bytes.len() > 32 * 1024 * 1024 {
                return Err("Technology files exceed 32 MiB.".into());
            }
        }
        Ok(lince_ailuros_project::session::sha256_hex(&bytes))
    }
}
