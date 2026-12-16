//! Exercise private publication through the on-disk v1 layout and the branch lease.
use super::*;

const TEMPORARIES: [&str; 3] = ["writing", "writing-1", "writing-2"];

fn next_bundle(branch: &mut Branch<'_>) -> Proposal {
    let mut change = Proposal {
        parent: None,
        actor: [1; 32],
        transaction: [2; 32],
        source: [3; 32],
        reservations: BTreeMap::new(),
        products: [(Product::Evidence, vec![0])].into(),
    };
    let first = branch.publish(&change, |_| Ok(())).unwrap();
    change.parent = Some(first);
    change.transaction = [4; 32];
    change.reservations.insert(7, 11);
    // Identical values appear both next to each other and across batches.
    // Even after deduplication eight different product files must survive.
    let bytes = |n: u8| vec![n; 4096 + usize::from(n)];
    change.products = [
        (Product::Scene, bytes(1)),
        (Product::Layout, bytes(1)),
        (Product::State, bytes(2)),
        (Product::Ledger, bytes(3)),
        (Product::Policy, bytes(4)),
        (Product::Evidence, bytes(5)),
        (Product::Selection, bytes(2)),
        (Product::Feedback, bytes(6)),
        (Product::Matrix, bytes(7)),
        (Product::Binding, bytes(1)),
        (Product::Native, bytes(8)),
    ]
    .into();
    change
}

fn assert_clean(dir: &Path) {
    for name in TEMPORARIES.into_iter().chain(["prepared-head"]) {
        assert!(!dir.join(name).try_exists().unwrap(), "leftover {name}");
    }
}

#[test]
fn grouped_products_stay_private_until_validation_and_recover_one_decision() {
    let temp = tempfile::tempdir().unwrap();
    let nested = temp.path().join("scenarios").join("private").join("branch");
    let dir = nested.as_path();
    assert!(!dir.try_exists().unwrap());
    let mut branch = Branch::open(dir).unwrap();
    let change = next_bundle(&mut branch);
    let prior = change.parent.unwrap();
    let prior_slot = fs::read(dir.join("private-decision")).unwrap();
    let expected = Manifest {
        version: 1,
        parent: change.parent,
        actor: change.actor,
        transaction: change.transaction,
        source: change.source,
        reservations: change.reservations.clone(),
        products: change
            .products
            .iter()
            .map(|(&k, v)| (k, digest(v)))
            .collect(),
    };
    let bytes = encode(&expected).unwrap();
    let root = digest(&bytes);
    let file = |hash| dir.join(blake3::Hash::from_bytes(hash).to_string());
    let receipt = dir.join(format!(
        "receipt-{}",
        blake3::Hash::from_bytes(change.transaction)
    ));

    let interrupted = branch.commit(
        &change,
        |_| panic!("validation started during preparation"),
        |phase| match phase {
            Phase::Stored(Product::Matrix) => Err("interrupted".into()),
            _ => Ok(()),
        },
    );
    assert_eq!(interrupted.unwrap_err(), "interrupted");
    drop(branch);
    let mut branch = Branch::open(dir).unwrap();
    assert_clean(dir);
    assert_eq!(branch.head().unwrap(), Some(prior));
    assert!(branch.manifest(root).is_err());
    assert!(
        branch
            .published(change.actor, change.transaction)
            .unwrap()
            .is_none()
    );

    let denied = branch.publish(&change, |manifest| {
        assert_eq!(manifest, &expected);
        assert_eq!(fs::read(file(root)).unwrap(), bytes);
        for (kind, value) in &change.products {
            assert_eq!(&fs::read(file(manifest.products[kind])).unwrap(), value);
        }
        assert_eq!(fs::read(dir.join("prepared-head")).unwrap(), root);
        assert_eq!(fs::read(dir.join("HEAD")).unwrap(), prior);
        assert_eq!(fs::read(dir.join("private-decision")).unwrap(), prior_slot);
        assert!(!receipt.try_exists().unwrap());
        Err("grant revoked".into())
    });
    assert_eq!(denied.unwrap_err(), "grant revoked");
    assert_clean(dir);
    assert!(branch.product(root, Product::Evidence).is_err());
    assert_eq!(branch.product(prior, Product::Evidence).unwrap(), [0]);
    drop(branch);

    let mut branch = Branch::open(dir).unwrap();
    assert_eq!(branch.head().unwrap(), Some(prior));
    assert!(
        branch
            .published(change.actor, change.transaction)
            .unwrap()
            .is_none()
    );
    let lost = branch.commit(
        &change,
        |manifest| {
            assert_eq!(manifest, &expected);
            Ok(())
        },
        |phase| match phase {
            Phase::Recorded => Err("lost reply".into()),
            _ => Ok(()),
        },
    );
    assert_eq!(lost.unwrap_err(), "lost reply");
    assert!(branch.head().is_err());
    drop(branch);

    let mut recovered = Branch::open(dir).unwrap();
    assert_clean(dir);
    assert_eq!(fs::read(dir.join("HEAD")).unwrap(), root);
    assert_eq!(fs::read(receipt).unwrap(), root);
    assert_eq!(
        recovered
            .published(change.actor, change.transaction)
            .unwrap(),
        Some(root)
    );
    assert_eq!(
        recovered
            .publish(&change, |_| panic!("repeat validation"))
            .unwrap(),
        root
    );
    for (kind, value) in change.products {
        assert_eq!(recovered.product(root, kind).unwrap(), value);
    }
}

#[test]
fn failed_group_staging_never_validates_and_reopening_reclaims_every_temporary() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let mut branch = Branch::open(dir).unwrap();
    let change = next_bundle(&mut branch);
    // A directory cannot be opened as a file, even by a privileged test runner.
    let obstruction = dir.join("writing-2");
    fs::create_dir(&obstruction).unwrap();
    assert!(
        branch
            .publish(&change, |_| panic!("validated a failed batch"))
            .is_err()
    );
    drop(branch);
    fs::remove_dir(obstruction).unwrap();
    // Simulate a process exit with every possible scratch name still present.
    for name in TEMPORARIES {
        let path = dir.join(name);
        if !path.try_exists().unwrap() {
            fs::write(path, b"partial").unwrap();
        }
    }
    let mut branch = Branch::open(dir).unwrap();
    assert_clean(dir);
    assert_eq!(branch.head().unwrap(), change.parent);
    assert!(
        branch
            .published(change.actor, change.transaction)
            .unwrap()
            .is_none()
    );
    let root = branch.publish(&change, |_| Ok(())).unwrap();
    drop(branch);
    let mut branch = Branch::open(dir).unwrap();
    assert_clean(dir);
    assert_eq!(
        branch
            .publish(&change, |_| panic!("revalidated a receipt"))
            .unwrap(),
        root
    );
    for (kind, value) in change.products {
        assert_eq!(branch.product(root, kind).unwrap(), value);
    }
}
