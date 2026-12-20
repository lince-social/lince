//! Authenticated local inventory operations. The restricted table has one
//! balance column. Every refresh rechecks the viewer and the exact grant.
use super::{Bucket, Lot, LotPrice, Movement, Operation};
use crate::driver::furnish_room::live::Setup;
use engine::{Engine, login::LoginSession, private_password::PasswordInput};
use lince_content::{
    jobs::Poster,
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    style::{LayoutStyle, Sizing},
    world::World,
};
use lince_controls::look;
use std::sync::Arc;
use tokio::sync::mpsc;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
enum Command {
    Login(String, PasswordInput),
    Logout,
    Watch(Lot, Bucket),
    Share(Lot, Bucket, String, bool),
    Post(Operation),
    Retry,
    Trace(Lot),
}
#[derive(Default)]
struct Ledger {
    login: Option<LoginSession>,
    watch: Option<(Lot, Bucket)>,
    last: Option<Operation>,
}

impl Ledger {
    async fn handle(&mut self, engine: &Engine, cmd: Command) -> Result<String, String> {
        let cmd = match cmd {
            Command::Login(name, password) => {
                *self = Self::default();
                let login = engine
                    .login_password(&name, password, None)
                    .await
                    .map_err(err)?;
                let label = format!("Signed in as {}", login.person_uid());
                self.login = Some(login);
                return Ok(label);
            }
            Command::Logout => {
                if let Some(login) = self.login.take() {
                    login.revoke();
                }
                *self = Self::default();
                return Ok("Signed out".into());
            }
            other => other,
        };
        let login = self.login.as_ref().ok_or("Sign in first")?;
        login.touch();
        let actor = login.person_uid();
        let operation = match cmd {
            Command::Watch(lot, bucket) => {
                self.watch = Some((lot, bucket));
                return Ok("Watching quantity".into());
            }
            Command::Share(lot, bucket, viewer, grant) => {
                login
                    .run(
                        engine,
                        true,
                        engine.share_inventory_quantity(actor, &viewer, &lot, &bucket, grant),
                    )
                    .await
                    .map_err(err)?;
                return Ok(if grant {
                    "Quantity shared".into()
                } else {
                    "Quantity grant revoked".into()
                });
            }
            Command::Trace(lot) => {
                let chain = login
                    .run(engine, false, engine.inventory_lineage(actor, &lot))
                    .await
                    .map_err(err)?;
                return Ok(format!("Origin lots · {}", chain.join(" ← ")));
            }
            Command::Post(op) => {
                self.last = Some(op.clone());
                op
            }
            Command::Retry => self.last.clone().ok_or("No operation to retry")?,
            _ => return Err("Sign in first".into()),
        };
        let cell = store::cells::local(&engine.store.pool)
            .await
            .map_err(err)?
            .ok_or("Missing origin Cell")?;
        let receipt = login
            .run(
                engine,
                true,
                engine.accept_inventory(actor, &cell.uid, &operation),
            )
            .await
            .map_err(err)?;
        Ok(format!(
            "{} · revision {} · {}",
            operation.request,
            receipt.revision,
            if receipt.replay {
                "already accepted"
            } else {
                "committed"
            }
        ))
    }

    async fn table(&self, engine: &Engine) -> String {
        let (Some(login), Some((lot, bucket))) = (&self.login, &self.watch) else {
            return String::new();
        };
        match login
            .run(
                engine,
                false,
                engine.inventory_quantity(login.person_uid(), lot, bucket),
            )
            .await
        {
            Ok(value) => format!(
                "{} · {bucket:?} · {value} minor units of {} · scale {}",
                lot.lot, lot.unit, lot.scale
            ),
            Err(_) => "Quantity unavailable".into(),
        }
    }
}

async fn run(
    engine: Arc<Engine>,
    poster: Poster,
    status: Signal<Arc<str>>,
    quantity: Signal<Arc<str>>,
    mut commands: mpsc::Receiver<Command>,
) {
    let mut changes = engine.watch_general_query_changes();
    let mut ledger = Ledger::default();
    loop {
        let expiry = ledger
            .login
            .as_ref()
            .map(|l| {
                l.expires()
                    .saturating_duration_since(std::time::Instant::now())
            })
            .unwrap_or_default();
        let message = tokio::select! {
            cmd=commands.recv()=>match cmd{
                Some(cmd)=>Some(ledger.handle(&engine,cmd).await.unwrap_or_else(|e|e)),
                None=>break
            },
            changed=changes.changed(),if ledger.login.is_some()=>{
                if changed.is_err(){break}
                None
            }
            _=tokio::time::sleep(expiry),if ledger.login.is_some()=>{
                ledger=Ledger::default();Some("Inventory sign-in expired".into())
            }
        };
        let table = ledger.table(&engine).await;
        poster.post(move |w| {
            if w.peek(status).is_some() {
                if let Some(text) = message {
                    w.set(status, text.into());
                }
                w.set(quantity, table.into());
            }
        });
    }
}

pub(crate) fn show(w: &mut World, page: NodeIdx) {
    inputs(w, page, None)
}

type Recovery = dyn Fn(&mut World) -> Result<(String, String, i64), String>;

/// Receipt only. Resolve the serial, idempotency key and effective time again on click.
pub(crate) fn recovery(w: &mut World, page: NodeIdx, source: Box<Recovery>) {
    inputs(w, page, Some(source))
}

fn inputs(w: &mut World, page: NodeIdx, recovery: Option<Box<Recovery>>) {
    let Some(setup) = w.ext::<Setup>() else {
        return;
    };
    let (Some(handle), Some(engine)) = (setup.0.runtime(), setup.0.engine()) else {
        return;
    };
    let status = w.signal(Arc::<str>::from("Sign in to inventory."));
    let quantity = w.signal(Arc::<str>::from(""));
    let (tx, rx) = mpsc::channel(8);
    handle.spawn(run(engine, w.poster(), status, quantity, rx));
    let fill = || LayoutStyle::default().w(Sizing::Fill(1.));
    let field = |w: &mut World, label: &str, initial: &str| {
        look::label(w, page, look::SMALL, look::MUTED, label);
        look::input(w, page, fill(), label, initial, 256)
    };
    let user = field(w, "Local account", "");
    let password = field(w, "Password", "");
    if let Some(field) = w.fields.get_mut(&password) {
        field.field.secret = true;
    }
    if let Some(role) = w.rows.semantics.get_mut(&password) {
        role.secret = true;
    }
    let button =
        |w: &mut World, name: &str, command: Box<dyn Fn(&mut World) -> Result<Command, String>>| {
            let tx = tx.clone();
            look::button(w, page, name, move |w| {
                let result = command(w).and_then(|cmd| {
                    tx.try_send(cmd)
                        .map_err(|_| "Ledger busy or unavailable".to_owned())
                });
                if let Err(error) = result {
                    w.set(status, error.into());
                }
            });
        };
    button(
        w,
        "Sign in",
        Box::new(move |w| {
            let password_input = PasswordInput::new(
                w.field_text(password)
                    .unwrap_or_default()
                    .as_bytes()
                    .to_vec(),
            );
            w.set_field_text(password, "");
            Ok(Command::Login(
                look::field_text(w, user),
                password_input.map_err(err)?,
            ))
        }),
    );
    button(w, "Sign out", Box::new(|_| Ok(Command::Logout)));
    look::value_label(
        w,
        page,
        fill(),
        look::BODY,
        look::INK,
        "Ledger status",
        move |w| w.get(status),
    );
    let owner = field(w, "Owner Person UID", "");
    let resource = field(w, "Resource Record UID", "");
    if let Some(source) = recovery {
        let location = field(w, "Recovery location", "");
        let custodian = field(w, "Custodian", "");
        let evidence = field(w, "Removal evidence Record UID", "");
        button(w, "Confirm receipt of recovered unit", Box::new(move |w| {
            let (lot, request, effective_at) = source(w)?;
            Ok(Command::Post(Operation {
                request,
                effective_at,
                evidence: look::field_text(w, evidence),
                stock: Lot {
                    resource: look::field_text(w, resource),
                    owner: look::field_text(w, owner),
                    unit: "each".into(),
                    scale: 0,
                    lot,
                    location: look::field_text(w, location),
                    custodian: look::field_text(w, custodian),
                },
                quantity: 1,
                movement: Movement::Receive { price: None },
            }))
        }));
        return;
    }
    let lot = field(w, "Lot", "supplier-17");
    let location = field(w, "Location", "mill");
    let custodian = field(w, "Custodian", "miller");
    let unit = field(w, "Unit", "kg");
    let scale = field(w, "Decimal places", "0");
    let order = field(w, "Order", "order-1");
    let stock = move |w: &World| -> Result<Lot, String> {
        Ok(Lot {
            resource: look::field_text(w, resource),
            owner: look::field_text(w, owner),
            unit: look::field_text(w, unit),
            scale: look::field_text(w, scale).parse().map_err(err)?,
            lot: look::field_text(w, lot),
            location: look::field_text(w, location),
            custodian: look::field_text(w, custodian),
        })
    };
    let bucket = field(
        w,
        "Quantity field · available, reserved or fulfilled",
        "available",
    );
    let balance = move |w: &World| -> Result<Bucket, String> {
        match look::field_text(w, bucket).as_str() {
            "available" => Ok(Bucket::Available),
            "reserved" => Ok(Bucket::Reserved(look::field_text(w, order))),
            "fulfilled" => Ok(Bucket::Fulfilled(look::field_text(w, order))),
            _ => Err("Choose available, reserved or fulfilled".into()),
        }
    };
    button(
        w,
        "Watch this quantity",
        Box::new(move |w| Ok(Command::Watch(stock(w)?, balance(w)?))),
    );
    look::value_label(
        w,
        page,
        fill(),
        look::BODY,
        look::INK,
        "Quantity only",
        move |w| w.get(quantity),
    );
    let viewer = field(w, "Restricted viewer Person UID", "");
    for (name, grant) in [
        ("Share this quantity", true),
        ("Revoke this quantity", false),
    ] {
        button(
            w,
            name,
            Box::new(move |w| {
                Ok(Command::Share(
                    stock(w)?,
                    balance(w)?,
                    look::field_text(w, viewer),
                    grant,
                ))
            }),
        );
    }
    let evidence = field(w, "Evidence Record UID", "");
    let amount = field(w, "Quantity in minor units", "100");
    let price = field(w, "Optional unit price in cents", "");
    let currency = field(w, "Currency", "BRL");
    let output = field(w, "Production output lot", "batch");
    let numerator = field(w, "Yield numerator", "4");
    let denominator = field(w, "Yield denominator", "5");
    for name in ["Receive", "Reserve", "Produce", "Deliver"] {
        button(
            w,
            name,
            Box::new(move |w| {
                let order = look::field_text(w, order);
                let number = |node| look::field_text(w, node).parse::<u64>().map_err(err);
                let movement = match name {
                    "Receive" => Movement::Receive {
                        price: if look::field_text(w, price).is_empty() {
                            None
                        } else {
                            Some(LotPrice {
                                currency: look::field_text(w, currency),
                                currency_scale: 2,
                                minor_cost: number(price)?,
                                per_minor_units: 1,
                            })
                        },
                    },
                    "Reserve" => Movement::Reserve {
                        order,
                        from_cell: None,
                    },
                    "Produce" => Movement::Produce {
                        order,
                        output_lot: look::field_text(w, output),
                        yield_num: number(numerator)?,
                        yield_den: number(denominator)?,
                    },
                    _ => Movement::Deliver { order },
                };
                Ok(Command::Post(Operation {
                    request: nucleus::new_uid("request"),
                    evidence: look::field_text(w, evidence),
                    effective_at: nucleus::execution::now().timestamp_micros(),
                    stock: stock(w)?,
                    quantity: number(amount)?,
                    movement,
                }))
            }),
        );
    }
    button(
        w,
        "Retry the same operation",
        Box::new(|_| Ok(Command::Retry)),
    );
    button(
        w,
        "Trace lot to supplier",
        Box::new(move |w| Ok(Command::Trace(stock(w)?))),
    );
}
