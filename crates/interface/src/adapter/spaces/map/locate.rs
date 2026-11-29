//! A fresh, private portal connection for a single user-initiated fix. Closing
//! the run drops the connection and the portal session owned by its unique name.
use futures::StreamExt;
use lince_map::Coordinate;
use std::collections::HashMap;
use zbus::{
    Connection, Proxy,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};
const PORTAL: &str = "org.freedesktop.portal.Desktop";
fn message(e: impl ToString) -> String {
    e.to_string()
}
pub(super) async fn once() -> Result<Coordinate, String> {
    let connection = Connection::session().await.map_err(message)?;
    let proxy = Proxy::new(
        &connection,
        PORTAL,
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Location",
    )
    .await
    .map_err(message)?;
    let token = nucleus::new_uid("location").replace('-', "_");
    let options = HashMap::from([
        ("session_handle_token", Value::from(token.as_str())),
        ("time-threshold", Value::from(3_u32)),
        ("distance-threshold", Value::from(0_u32)),
        ("accuracy", Value::from(5_u32)),
    ]);
    let session: OwnedObjectPath = proxy
        .call("CreateSession", &(options,))
        .await
        .map_err(message)?;
    let sender = connection
        .unique_name()
        .ok_or("Missing portal session identity")?
        .as_str()
        .trim_start_matches(':')
        .replace('.', "_");
    let path = format!("/org/freedesktop/portal/desktop/request/{sender}/{token}");
    let request = Proxy::new(
        &connection,
        PORTAL,
        path.as_str(),
        "org.freedesktop.portal.Request",
    )
    .await
    .map_err(message)?;
    let mut permission = request.receive_signal("Response").await.map_err(message)?;
    let mut fixes = proxy
        .receive_signal("LocationUpdated")
        .await
        .map_err(message)?;
    let options = HashMap::from([("handle_token", Value::from(token.as_str()))]);
    let _: OwnedObjectPath = proxy
        .call("Start", &(&session, "", options))
        .await
        .map_err(message)?;
    let reply = permission
        .next()
        .await
        .ok_or("Location permission request closed")?;
    let (code, _): (u32, HashMap<String, OwnedValue>) =
        reply.body().deserialize().map_err(message)?;
    if code != 0 {
        return Err("Location permission was denied".into());
    }
    while let Some(update) = fixes.next().await {
        let (owner, v): (OwnedObjectPath, HashMap<String, OwnedValue>) =
            update.body().deserialize().map_err(message)?;
        if owner != session {
            continue;
        }
        let (sec, us) = v
            .get("Timestamp")
            .ok_or("Portal capture time missing")?
            .downcast_ref::<(u64, u64)>()
            .map_err(message)?;
        let capture = sec
            .checked_mul(1000)
            .and_then(|ts| ts.checked_add(us / 1000))
            .and_then(|ts| i64::try_from(ts).ok())
            .ok_or("Invalid portal capture time")?;
        if !(0..60_000).contains(
            &chrono::Utc::now()
                .timestamp_millis()
                .saturating_sub(capture),
        ) {
            continue;
        }
        let coordinate = |key| {
            v.get(key)
                .and_then(|v| f64::try_from(v).ok())
                .ok_or("Invalid portal coordinates")
        };
        let point = Coordinate {
            latitude: coordinate("Latitude")?,
            longitude: coordinate("Longitude")?,
        };
        if !point.valid() {
            return Err("Invalid device position".into());
        }
        return Ok(point);
    }
    Err("Location portal closed".into())
}
