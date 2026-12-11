use std::process::Command;
use std::sync::atomic::AtomicUsize;
use std::time::{Duration, Instant};

use super::*;


/// Cells per axis of the coarse proxy.
const PROXY_CELLS: u32 = 4;

/// The grant the fixture's products are recorded under.
const GRANT: Grant = Grant(0x5EED);

/// Set in the second process: the cache directory and the key it fetches.
const CHILD: &str = "LINCE_INCREMENTAL_PRODUCT_CHILD";

/// The file in the cache directory where the second process writes what it got (its stdout
/// interleaves with the test harness's own lines).
const REPORT: &str = "second-process-report.txt";

/// A unit sphere of 16 rings and 32 columns: 561 positions and 960 triangles (the poles' rows
/// leave out their empty triangles), its positions computed in f32 as a glTF file would hold them.
pub(crate) fn globe() -> Mesh {
    const LATITUDE: usize = 16;
    const LONGITUDE: usize = 32;
    let mut positions = Vec::new();
    for row in 0..=LATITUDE {
        let theta = std::f32::consts::PI * row as f32 / LATITUDE as f32;
        for column in 0..=LONGITUDE {
            let phi = std::f32::consts::TAU * column as f32 / LONGITUDE as f32;
            positions.push(
                [theta.sin() * phi.cos(), theta.cos(), theta.sin() * phi.sin()].map(f64::from),
            );
        }
    }
    let mut triangles = Vec::new();
    for row in 0..LATITUDE {
        for column in 0..LONGITUDE {
            let a = (row * (LONGITUDE + 1) + column) as u32;
            let b = a + 1;
            let c = a + (LONGITUDE + 1) as u32;
            let d = c + 1;
            if row != 0 {
                triangles.push([a, b, c]);
            }
            if row + 1 != LATITUDE {
                triangles.push([b, d, c]);
            }
        }
    }
    Mesh::new(positions, triangles)
}

#[test]
fn the_fixture_mesh_has_its_bounds_and_counts() {
    let dir = tempfile::tempdir().expect("temp dir");
    let products = Products::open(dir.path()).expect("open the cache");
    let mesh = globe().encode();
    let first = products
        .produce(&BoundsSummary, &[&mesh], &(), GRANT)
        .expect("produce");
    let summary = Summary::decode(&first.bytes).expect("a summary");
    assert_eq!(summary.vertices, 561);
    assert_eq!(summary.faces, 960);
    assert_eq!(summary.min, [-1.0; 3]);
    assert_eq!(summary.max, [1.0; 3]);

    let again = products
        .produce(&BoundsSummary, &[&mesh], &(), GRANT)
        .expect("produce");
    assert_eq!(first.source, Source::Computed);
    assert_eq!(again.source, Source::Cache, "looked up before dispatch");
    assert_eq!(again.content, first.content);
    assert_eq!(products.computed(), 1);
}

#[test]
fn the_coarse_proxy_is_smaller_and_inside_the_mesh() {
    let dir = tempfile::tempdir().expect("temp dir");
    let products = Products::open(dir.path()).expect("open the cache");
    let mesh = globe();
    let proxy = products
        .produce(&CoarseProxy, &[&mesh.encode()], &PROXY_CELLS, GRANT)
        .expect("produce");
    let proxy = Mesh::decode(&proxy.bytes).expect("the proxy is a mesh");
    assert!(!proxy.triangles.is_empty());
    assert!(proxy.triangles.len() < mesh.triangles.len() / 4);
    assert!(proxy.positions.len() < mesh.positions.len() / 4);
    let outer = mesh.bounds();
    let inner = proxy.bounds();
    for axis in 0..3 {
        assert!(inner.min[axis] >= outer.min[axis] && inner.max[axis] <= outer.max[axis]);
    }
    let same = CoarseProxy
        .run(&[&mesh.encode()], &PROXY_CELLS)
        .expect("run");
    assert_eq!(same, proxy.encode(), "deterministic");
}

/// The same operator under another version.
struct NextProxy;

impl Operator for NextProxy {
    const NAME: &'static str = CoarseProxy::NAME;
    const VERSION: u32 = CoarseProxy::VERSION + 1;
    type Params = u32;

    fn run(&self, inputs: &[&[u8]], cells: &u32) -> io::Result<Vec<u8>> {
        CoarseProxy.run(inputs, cells)
    }
}

#[test]
fn the_key_covers_the_operator_version_inputs_and_parameters() {
    let a = Digest::of_bytes(b"a");
    let b = Digest::of_bytes(b"b");
    let key = product_key::<CoarseProxy>(&[a, b], &4);
    assert_eq!(key, product_key::<CoarseProxy>(&[a, b], &4));
    assert_ne!(key, product_key::<NextProxy>(&[a, b], &4));
    assert_ne!(key, product_key::<CoarseProxy>(&[a, b], &5));
    assert_ne!(key, product_key::<CoarseProxy>(&[b, a], &4));
    assert_ne!(key, product_key::<CoarseProxy>(&[a], &4));
}

/// An operator that waits until three other requests have joined it.
struct Slow<'a> {
    products: &'a Products,
    runs: AtomicUsize,
}

impl Operator for Slow<'_> {
    const NAME: &'static str = "slow-test";
    const VERSION: u32 = 1;
    type Params = ();

    fn run(&self, inputs: &[&[u8]], _params: &()) -> io::Result<Vec<u8>> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        let start = Instant::now();
        while self.products.joined() < 3 && start.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(inputs.concat())
    }
}

#[test]
fn identical_requests_join_the_one_in_flight() {
    let dir = tempfile::tempdir().expect("temp dir");
    let products = Products::open(dir.path()).expect("open the cache");
    let slow = Slow {
        products: &products,
        runs: AtomicUsize::new(0),
    };
    let input = b"input".as_slice();
    let mut sources = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    products
                        .produce(&slow, &[input], &(), GRANT)
                        .expect("produce")
                        .source
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("a request thread"))
            .collect::<Vec<_>>()
    });
    sources.sort_by_key(|source| *source != Source::Computed);
    assert_eq!(
        sources,
        [
            Source::Computed,
            Source::Joined,
            Source::Joined,
            Source::Joined
        ]
    );
    assert_eq!(slow.runs.load(Ordering::SeqCst), 1);
}

#[test]
fn a_product_is_served_only_under_its_own_grant() {
    let dir = tempfile::tempdir().expect("temp dir");
    let products = Products::open(dir.path()).expect("open the cache");
    let made = products
        .produce(&CoarseProxy, &[&globe().encode()], &PROXY_CELLS, GRANT)
        .expect("produce");
    assert!(matches!(
        products.fetch(&made.key, &[Grant(1)]),
        Err(ServeError::Denied)
    ));
    let served = products
        .fetch(&made.key, &[Grant(1), GRANT])
        .expect("served")
        .expect("made");
    assert_eq!(served, made.bytes);
    let unknown = ProductKey(Digest::of_bytes(b"never made"));
    assert!(matches!(products.fetch(&unknown, &[GRANT]), Ok(None)));
}

/// R0176: an output computed from a superseded generation is kept as an older result and never
/// becomes current.
#[test]
fn a_late_output_never_becomes_current() {
    let mut heads = Heads::new();
    let target = 7u32;
    let first = heads.advance(target);
    let early = ProductKey(Digest::of_bytes(b"from the first generation"));
    let second = heads.advance(target);
    let late = ProductKey(Digest::of_bytes(b"from the second generation"));
    assert_eq!(heads.offer(target, second, late), Placed::Current);
    assert_eq!(heads.offer(target, first, early), Placed::Older);
    assert_eq!(heads.current(target), Some(late));
    assert_eq!(heads.older(target), [(first, early)]);
}

/// The second process of the test below: fetches the product by key, asks for it again by its
/// inputs, and writes what it got and how many times it ran an operator to [`REPORT`].
#[test]
fn second_process_child() {
    let Ok(spec) = std::env::var(CHILD) else {
        return;
    };
    let (dir, key) = spec.split_once('|').expect("directory|key");
    let key = ProductKey(Digest::from_hex(key).expect("a key in hex"));
    let products = Products::open(dir).expect("open the cache");
    let fetched = products
        .fetch(&key, &[GRANT])
        .expect("served")
        .expect("made");
    let again = products
        .produce(&CoarseProxy, &[&globe().encode()], &PROXY_CELLS, GRANT)
        .expect("produce");
    let denied = matches!(products.fetch(&key, &[Grant(1)]), Err(ServeError::Denied));
    let report = format!(
        "{} {} {:?} {} {denied}",
        Digest::of_bytes(&fetched),
        products.computed(),
        again.source,
        again.content,
    );
    std::fs::write(Path::new(dir).join(REPORT), report).expect("write the report");
}

/// INC.W01, second check: a second process fetches the coarse proxy by its key, and asks for it
/// by its inputs, without recomputing it; another grant is refused.
#[test]
fn a_second_process_fetches_the_proxy_by_key_without_recomputing() {
    if std::env::var(CHILD).is_ok() {
        return;
    }
    let dir = tempfile::tempdir().expect("temp dir");
    let products = Products::open(dir.path()).expect("open the cache");
    let made = products
        .produce(&CoarseProxy, &[&globe().encode()], &PROXY_CELLS, GRANT)
        .expect("produce");
    assert_eq!(made.source, Source::Computed);

    let output = Command::new(std::env::current_exe().expect("the test binary"))
        .args([
            "--exact",
            "products::tests::second_process_child",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(
            CHILD,
            format!("{}|{}", dir.path().display(), made.key.0.to_hex()),
        )
        .output()
        .expect("run the second process");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "the second process failed:\n{stdout}\n{stderr}"
    );
    let report = std::fs::read_to_string(dir.path().join(REPORT)).unwrap_or_else(|error| {
        panic!("the second process wrote no report ({error}):\n{stdout}\n{stderr}")
    });
    assert_eq!(
        report,
        format!("{} 0 Cache {} true", made.content, made.content)
    );
}
