//! Exercise each registered Laboratory worker with a sealed specimen. A
//! successful dispatch must return the requested method and one adopted
//! payload with the expected bytes, digest and method-specific result.
use super::*;
use lince_laboratory::{self as lab, geist, scalar_study::Study};
use lince_worker::{Budget, Cancel, ContentDir, Input, Job, JobResult, Launcher, Outcome,
    Request, Requirement, SealedBlob};

fn encoded(value: &impl serde::Serialize) -> Vec<u8> {
    serde_json::to_vec(value).unwrap()
}

struct Bench<'a> {
    launcher: Launcher,
    store: ContentDir,
    budget: Budget,
    out: &'a mut Receipts,
}

impl Bench<'_> {
    fn run(&mut self, declaration: &str, name: &str, input: &[u8], params: &[u8]) -> Vec<u8> {
        let method = lab::METHODS.iter().find(|m|m.name==name).unwrap();
        assert!((method.run)(&[0xff],params).is_err(),"{name} accepted a missing specimen");
        let limits = geist::worker::admission::LAB;
        let request = Request {
            name:"native-study".into(),
            job:Job::StoredMethod {name:name.into(),input:0,parameters:params.to_vec()},
            inputs:vec![Input::Sealed(SealedBlob::from_bytes("subject",input).unwrap())],
            limits, readable:vec![], requirement:Requirement::LabelTrusted,
        };
        let report = self.launcher.run(request,self.budget.reserve(&limits).unwrap(),
            &Cancel::new().unwrap(),&mut self.store);
        let Outcome::Completed(JobResult::Method {name:method,answer,..}) = &report.outcome else {
            panic!("{declaration} ({name}) failed: {:?}", report.outcome);
        };
        assert_eq!(method,name);
        let [file] = report.adopted.as_slice() else {panic!("Missing {name} receipt")};
        assert_eq!(file.name,"answer");
        assert_eq!(file.hash.as_bytes(),answer.as_slice());
        let raw = std::fs::read(self.store.path_of(&file.hash)).unwrap();
        assert_eq!(raw.len() as u64,file.len);
        assert!(!raw.is_empty());
        assert_eq!(&geist::digest(&raw),file.hash.as_bytes());
        let receipt = json!({"method":method,"bytes":file.len,
            "input":geist::digest(input),"parameters":geist::digest(params),"output":answer});
        record(self.out,"studies",declaration,&receipt,"malformed specimen for this method");
        raw
    }

    fn scalar<S: Study>(&mut self, module: &str) {
        let input = lab::scalar_study::Specimen {
            source:S::SOURCE.into(),parameters:S::DEFAULT.into(),resolution:128,
        };
        let declaration = format!("<{module}::Methodasscalar_study::Study>::METHOD");
        let answer = self.run(&declaration,S::METHOD,&encoded(&input),S::METHOD.as_bytes());
        let text = std::str::from_utf8(&answer).unwrap();
        assert!(text.starts_with(&format!("{} · {} · 128 subdivisions",S::METHOD,S::SOURCE)));
        assert!(!text.contains("invalid comparison") && !text.contains("outside tolerance"),"{text}");
    }

    fn profiles(&mut self) {
        macro_rules! profiles {
            ($($id:ident),*) => {$({
                let profile = &lab::$id::PROFILE;
                let raw = self.run(concat!(stringify!($id),"::PROFILE.worker"),
                    profile.worker.name,profile.fixture.as_bytes(),&[]);
                let report: Value = serde_json::from_slice(&raw).unwrap();
                assert_eq!(report["method"],profile.worker.name);
                assert!(report["result"]["summary"].is_string());
                assert!(report["result"]["comparison"].is_object());
            })*};
        }
        profiles!(lj_minimum,lj_motion,hydrogen_orbital,reaction_crossing,conformation_score,
            oxygen_equilibrium,robertson,phase_exchange,spruce_growth);
        macro_rules! scalar {
            ($($id:ident),*) => {$(self.scalar::<lab::$id::Method>(stringify!($id));)*};
        }
        scalar!(relaxation_cycle,cohesive_opening,coupon_press,soil_settlement,thermal_expansion,
            thermoelastic_step,laminar_channel,acoustic_duct,strand_vibration,forward_hinge,
            isometric_force,tissue_relaxation);
    }

    fn reference_studies(&mut self) {
        // Compare the archived worker output byte-for-byte with the native
        // method on this exact source and these exact numerical conditions.
        let mut check = |member:&str, name:&str, input:&[u8], fields:&[&str]| {
            let params = encoded(&fields);
            let raw = self.run(member,name,input,&params);
            let method = lab::METHODS.iter().find(|m|m.name==name).unwrap();
            assert_eq!((method.run)(input,&params).unwrap(),raw,"{name}");
            if member.ends_with("::SECTION") {
                let (report,rgb):(String,Vec<u8>) = serde_json::from_slice(&raw).unwrap();
                assert!(!report.is_empty());
                assert_eq!(rgb.len(),96*96*3);
                assert!(rgb.windows(2).any(|p|p[0]!=p[1]));
            }
            raw
        };
        check("trace_resistance::METHOD",lab::trace_resistance::METHOD,
            include_bytes!("../../../../ecad/tests/fixtures/b43.json"),&["4","35","10","5"]);
        for (member,method) in [("coax_field::SECTION",lab::coax_field::SECTION),
            ("coax_field::METHOD",lab::coax_field::METHOD)] {
            check(member,method,b"Concentric electrodes revision 1",&["1","4","5","2","32"]);
        }
        check("led_curve::METHOD",lab::led_curve::METHOD,
            include_bytes!("../../../../ecad/fixtures/parts/spice/LED_Red.lib"),&["1.8","300"]);
        for (member,method) in [("film_growth::SECTION",lab::film_growth::SECTION),
            ("film_growth::METHOD",lab::film_growth::METHOD)] {
            check(member,method,b"Oxide coupon revision 1",&["planar oxidation","oxide-top","0.1","1","128"]);
        }
        check("water_photons::METHOD",lab::water_photons::METHOD,
            b"NIST liquid water attenuation table, 100 keV row",&["100","4","8192","7"]);
        check("decay_inventory::METHOD",lab::decay_inventory::METHOD,
            b"I-131 parent inventory, EPA 2021 archived half-life table",&["1000","8.02","128"]);
        check("heat_response::METHOD",lab::heat_response::METHOD,
            b"Normalized stable thermal-response fixture revision 1",&["5","10","256"]);
        check("orbit::METHOD",lab::orbit::METHOD,
            b"Planar bound Kepler orbit in canonical units revision 1",&["0.2","1","128"]);
        if let Some(path) = std::env::var_os("LINCE_DE440S") {
            let kernel = std::fs::read(path).unwrap();
            let answer = check("planet_position::METHOD",lab::planet_position::METHOD,
                &kernel,&["TDB","86400000000"]);
            assert_eq!(std::str::from_utf8(&answer).unwrap().matches("within limit").count(),3);
        }
    }

    fn engineering(&mut self) {
        use lab::bracket::{self,history::{self,BRACKET}};
        let mesh = include_bytes!("../../../../world/src/elasticity/mesh-v1.json");
        let parameters = json!({"revision":1,"source":"B12-rectangular-part","support":"root-x0",
            "loaded_face":"tip-xL","material_region":"solid","young_pa":70e9,"poisson":0.0,
            "load_n":0.1,"case":"AxialPatch","tier":"Bricks","fine":false});
        let raw = self.run("elasticity::METHOD",lab::elasticity::METHOD,mesh,&encoded(&parameters));
        let result: Value = serde_json::from_slice(&raw).unwrap();
        assert!(result["free_dofs"].as_u64().unwrap()>0);
        assert!(result["energy_j"].as_f64().unwrap()>0.);
        let evidence = json!({"schema":1,"revision":"bench-1","entries":[{
            "id":"reference","material":"synthetic","source":"generated","source_revision":"1",
            "license":"test","retrieved":"offline","method":"fixture","kelvin":[290.,310.],
            "pressure_pa":[100000.,102000.],"value":{"Density":{"value":1000.,"unit":"kg/m3"}}}]});
        let raw = self.run("material_import::METHOD",lab::material_import::METHOD,&encoded(&evidence),&[]);
        let result: Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(result["pack"]["entries"][0]["value"],evidence["entries"][0]["value"]);
        let sketch = encoded(&BRACKET);
        assert_eq!(self.run("bracket::METHOD",bracket::METHOD,&sketch,&[]),
            bracket::method(&sketch,&[]).unwrap());
        let start = encoded(&history::Build::first(BRACKET).unwrap());
        let edit = &history::features()[0];
        let raw = self.run("bracket::history::METHOD",history::METHOD,&start,edit);
        assert_ne!(raw,start);
        assert_eq!(raw,history::method(&start,edit).unwrap());
        let part = history::carrier(BRACKET).unwrap();
        let base = encoded(&history::Step::base(&part).unwrap());
        let step = &history::part_features(&part).unwrap()[0];
        let raw = self.run("bracket::history::PART_METHOD",history::PART_METHOD,&base,step);
        assert_ne!(raw,base);
        assert_eq!(raw,history::part_method(&base,step).unwrap());
        let drawing = bracket::exchange::EXAMPLE;
        let raw = self.run("bracket::exchange::METHOD",bracket::exchange::METHOD,drawing,&[]);
        assert_eq!(raw,bracket::exchange::inspect(drawing).unwrap().as_bytes());
        let params = lab::study::Parameters {name:lab::FIXTURE_NAME.into(),conditions:Default::default()};
        let raw = self.run("study::METHOD",lab::study::METHOD,lab::FIXTURE.as_bytes(),&encoded(&params));
        lab::study::decode(&raw).unwrap();
        let triangle = triangle();
        let raw = self.run("glb::METHOD",lab::glb::METHOD,&triangle,&[]);
        let geometry:lab::glb::Geometry = serde_json::from_slice(&raw).unwrap();
        assert_eq!(geometry.primitives.len(),1);
        assert!(geometry.fuel_used>0);
    }

    fn circuits(&mut self) {
        use lab::{avr_gpio as avr,firmware_mcu as mcu,opamp,opamp_dc};
        let raw = self.run("avr_gpio::METHOD",avr::METHOD,avr::PROGRAM.as_bytes(),&[]);
        assert!(std::str::from_utf8(&raw).unwrap().contains("BREAK at cycle 8"));
        let flash = mcu::fixture();
        let digest = mcu::image_hash(&flash);
        let params = json!({"image_hash":digest,"instructions":1,"pin3":true,"stop":[],"after":0});
        let raw = self.run("firmware_mcu::METHOD",mcu::METHOD,&flash,&encoded(&params));
        let capture:mcu::Capture = serde_json::from_slice(&raw).unwrap();
        assert_eq!((capture.pc,capture.retired),(0x42000004,1));
        let params = json!({"Slice":{"occurrence":7,"flash":digest,"action":"PowerCycle","snapshot":null,
            "instructions":1,"pin3":true,"adc":[0.,0.]}});
        let raw = self.run("firmware_mcu::BOARD","electronics.rv32-laboratory-board/1",
            &flash,&encoded(&params));
        let frame:mcu::Frame = serde_json::from_slice(&raw).unwrap();
        assert_eq!((frame.device.pc,frame.retired),(capture.pc,1));
        assert_eq!(frame.device.occurrence,7);
        let raw = self.run("opamp::METHOD",opamp::METHOD,opamp::SOURCE,b"false");
        let reference:[f64;2] = serde_json::from_slice(&raw).unwrap();
        let pins = json!({"nodes":["OUTA","INA-","INA+","VEE","INB+","INB-","OUTB","VCC"],
            "drives":[null,0.00001,0.00003,-5.,0.00001,0.00002,null,5.]});
        let raw = self.run("opamp_dc::METHOD",opamp_dc::METHOD,opamp::SOURCE,&encoded(&pins));
        let solved:[f64;2] = serde_json::from_slice(&raw).unwrap();
        for (a,b) in reference.into_iter().zip(solved) {
            assert!((a-b).abs()<1e-10);
        }
    }

    fn geist(&mut self) {
        use geist::{control::worker as control,engineering::document,goals::Session,site::project,worker};
        let subject = worker::Subject::Clock;
        let draft = subject.draft();
        let task = subject.resolve(draft.clone()).unwrap();
        let source = task.offer().base;
        let mut cost = subject.cost(&task).unwrap();
        let mut session = Session::new(task).unwrap();
        cost.wall_ms=cost.wall_ms.min(session.remaining().wall_ms);
        let ticket=session.reserve(*draft.methods.first().unwrap(),*draft.products.first().unwrap(),cost).unwrap();
        let input=encoded(&worker::InputData {subject,draft,ticket});
        let raw=self.run("geist::worker::METHOD",worker::METHOD.name,&input,&geist::digest(&input));
        worker::decode(&raw,ticket,source).unwrap();

        let beam=json!({"operation":"beam","grain_rad":0.0,"load_n":1.,
            "length_m":1.0,"width_m":0.1,"depth_m":0.1});
        let raw=self.run("geist::engineering::document::METHOD",document::METHOD.name,&encoded(&beam),&[]);
        let report:Value=serde_json::from_slice(&raw).unwrap();
        assert!(report["deflection_m"].as_f64().unwrap()>0.);

        let task=control::Task::Infer {model:Model::rule("x0*2",1,1).unwrap(),
            input:vec![3.],state:vec![]};
        let input=encoded(&task);
        let hash=geist::digest(&input);
        let raw=self.run("geist::control::worker::METHOD",control::METHOD.name,&input,&hash);
        assert_eq!(raw,(control::METHOD.run)(&input,&hash).unwrap());
        let input=encoded(&project::Request::example());
        let hash=geist::digest(&input);
        let raw=self.run("geist::site::project::METHOD",project::METHOD.name,&input,&hash);
        let reply:project::Reply=serde_json::from_slice(&raw).unwrap();
        assert_eq!(reply.source,hash);
        assert_eq!(reply.receipts.len(),3);
    }
}

fn triangle() -> Vec<u8> {
    let mut positions = [0_f32,0.,0.,1.,0.,0.,0.,1.,0.].into_iter()
        .flat_map(f32::to_le_bytes).collect::<Vec<_>>();
    positions.extend([0,1,2,0]);
    let mut doc = encoded(&json!({"asset":{"version":"2.0"},"buffers":[{"byteLength":39}],
        "bufferViews":[{"buffer":0,"byteLength":36},{"buffer":0,"byteOffset":36,"byteLength":3}],
        "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"},
            {"bufferView":1,"componentType":5121,"count":3,"type":"SCALAR"}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0},"indices":1}]}]}));
    doc.resize(doc.len().next_multiple_of(4),b' ');
    let mut bytes=b"glTF".to_vec();
    bytes.extend(2_u32.to_le_bytes());
    bytes.extend(((28+doc.len()+positions.len()) as u32).to_le_bytes());
    for (kind,chunk) in [(b"JSON",doc),(b"BIN\0",positions)] {
        bytes.extend((chunk.len() as u32).to_le_bytes());
        bytes.extend_from_slice(kind);
        bytes.extend(chunk);
    }
    bytes
}

pub(super) fn exercise(out: &mut Receipts) {
    let root=tempfile::tempdir().unwrap();
    let store=tempfile::tempdir().unwrap();
    let limits=geist::worker::admission::LAB;
    let mut bench=Bench {
        launcher:Launcher::this_program(root.path().to_owned()).unwrap(),
        store:ContentDir::new(store.path()).unwrap(),
        budget:Budget::new(limits.memory,limits.cores),
        out,
    };
    bench.profiles();
    bench.reference_studies();
    bench.engineering();
    bench.circuits();
    bench.geist();
}
