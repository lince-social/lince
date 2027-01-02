use super::{CellRuntime, test_cell};
use crate::adapter::fiote::iris::execute;
use lince_fiote_castle::session::iris::{
    Appearance, LIBRARY, Preset, Recipe, Request, Response, SCHEMA,
};
use std::sync::Arc;

async fn submit(cell: &CellRuntime, req: Request) -> Result<Response, Arc<str>> {
    let result = execute(cell.clone(), serde_json::to_string(&req).unwrap())
        .await?
        .unwrap();
    Ok(result.get::<Response>().unwrap().clone())
}
#[tokio::test]
async fn xeno_iridescence_keeps_presets_device_local_and_independent() {
    let cell = test_cell().await;
    let pool = &cell.store.pool;
    let initial = submit(&cell, Request::Load(String::new())).await.unwrap();
    let owner = initial.owner;
    let mut library = initial.library.unwrap();
    let mut recipe = Recipe::seeded(1337);
    recipe.live = true;
    recipe.tick_ms = 80;
    recipe.settings[4].range(-10, 64);
    recipe.settings[4].locked = true;
    recipe.drift = 0.1875;
    let id = "01f362aa00cd42ef".to_owned();
    let key = format!("{LIBRARY}.preset.{id}");
    assert!(nucleus::social::private_sync_field(
        "record_extension",
        &key
    ));
    assert!(nucleus::social::private_sync_field(
        "record_extension",
        LIBRARY
    ));
    assert!(!nucleus::social::private_sync_field(
        "record_extension",
        SCHEMA
    ));
    library.entries.push(Preset {
        id,
        name: "One".into(),
        recipe: recipe.clone(),
        placement: Default::default(),
    });
    library.revision = 1;
    let save = |library| Request::Library {
        owner: owner.clone(),
        library,
    };
    submit(&cell, save(library.clone())).await.unwrap();
    let json = store::records::get_extension(pool, &owner, &key)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::from_value::<Preset>(json).unwrap(),
        library.entries[0]
    );
    assert!(submit(&cell, save(library.clone())).await.is_err());
    let pattern = Appearance {
        portrait: Some(recipe.clone()),
        coat: Some(recipe.clone()),
        ..Default::default()
    };
    let apply = |target| Request::Apply {
        owner: owner.clone(),
        target,
        value: pattern.clone(),
    };
    assert!(submit(&cell, apply(nucleus::new_uid("r"))).await.is_err());
    submit(&cell, apply(owner.clone())).await.unwrap();
    library.revision += 1;
    library.entries[0].name = "Two".into();
    library.entries[0].recipe.seed = 7;
    submit(&cell, save(library.clone())).await.unwrap();
    let reopened = submit(&cell, Request::Load(owner.clone())).await.unwrap();
    assert_eq!(reopened.appearance, pattern);
    assert_eq!(reopened.library.unwrap(), library);
    library.entries.clear();
    library.revision += 1;
    submit(&cell, save(library)).await.unwrap();
    assert!(
        store::records::get_extension(pool, &owner, &key)
            .await
            .unwrap()
            .is_none()
    );
    let after = submit(&cell, Request::Load(owner.clone())).await.unwrap();
    assert!(after.library.unwrap().entries.is_empty());
    assert_eq!(after.appearance, pattern);
}
