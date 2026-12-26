use super::*;
use crate::workspace::lifecycle::Plan;

pub(in crate::geist) fn handles(intent: &Intent) -> bool {
    matches!(intent,Intent::Check(call)|Intent::Apply {call,..} if matches!(call.member.as_str(),"workspace/create-workspace"|"workspace/rename-workspace"))
}

pub(in crate::geist) async fn dispatch(
    poster: &Poster,
    session: bool,
    intent: Intent,
) -> Result<Value, String> {
    let (call, apply) = match intent {
        Intent::Check(call) => (call, None),
        Intent::Apply {
            call,
            guard,
            binding,
            ticket,
            expires_at_ms,
        } => (call, Some((guard, binding, ticket, expires_at_ms))),
        _ => return Err("Choose a workspace edit.".into()),
    };
    if call.owner != "desktop" || !call.part.is_empty() {
        return Err("Choose the workspace itself.".into());
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    poster.post(move |w| {
        if tx.is_closed() {
            return;
        }
        let mut prepare = || -> Result<_, String> {
            let checked = super::super::route(w, call.clone(), session, None)?;
            let op = resolve(w, &call)?;
            let (_, engine) =
                crate::canvas_host::inspector::backend(w).ok_or("Open the local workspace.")?;
            let plan = Plan::resolve(w, &engine, &op)?;
            Ok((engine, plan, checked))
        };
        let _ = tx.send(prepare());
    });
    let (engine, plan, checked) = rx.await.map_err(|_| "The desktop closed.")??;
    let revision = plan.inspect(&engine).await?;
    let guard =
        nucleus::json::sha256_hex(&("desktop.workspace.v1", &checked["guard"], &plan, revision))
            .map_err(|e| e.to_string())?;
    let Some((expected, binding, ticket, expires)) = apply else {
        return Ok(json!({"review":true,"queued":false,"guard":guard,"mutation":plan.mutation}));
    };
    if expected != guard {
        return Err("The workspace changed. Review the edit again.".into());
    }
    let remaining = expires.saturating_sub(nucleus::execution::now().timestamp_millis());
    if remaining <= 0 {
        return Err("Workspace review expired.".into());
    }
    let digest = nucleus::json::sha256(&("desktop.workspace.v1", &ticket, &binding))
        .map_err(|e| e.to_string())?;
    let bits = u128::from_be_bytes(
        digest[..16]
            .try_into()
            .map_err(|_| "Invalid delivery identity.")?,
    );
    let id = format!("request_{}", nucleus::ulid_from((bits >> 80) as u64, bits));
    let receipt = tokio::time::timeout(
        Duration::from_millis(remaining.min(5000) as u64),
        plan.commit(&engine, revision, id),
    )
    .await
    .map_err(|_| "Workspace review expired.")??;
    Ok(json!({"ticket":ticket,"owner":"desktop","outcome":{"queued":false,"receipt":receipt}}))
}
