//! The same inventory is available at the bill and while making the review.
use super::super::{project, studies::records};
use super::*;
use lince_ailuros_project::dependencies::{
    Purpose,
    privacy::{portable_item, public_text},
};
use lince_ailuros_project::session::sha256_hex;

const PAGE: usize = 10;

fn summary(s: &Session, page: usize) -> Result<String, String> {
    let items = project::inventory(s)?;
    let files = s.sources();
    let review = s.verified_review();
    let links = review.bindings(s);
    let pages = files.len().max(items.len()).div_ceil(PAGE).max(1);
    if page == 0 || page > pages {
        return Err(format!("Choose an inventory page from 1 to {pages}."));
    }
    let mut lines = vec![format!(
        "{} package members · {} declared dependencies · page {page} of {pages}",
        files.len(),
        items.len()
    )];
    let from = (page - 1) * PAGE;
    let label = |text: &str| {
        if public_text(text) {
            text.to_owned()
        } else {
            format!("local record {}", &sha256_hex(text.as_bytes())[..12])
        }
    };
    for item in items.iter().skip(from).take(PAGE) {
        if !portable_item(item) {
            lines.push(format!(
                "{} · private declaration · review locally",
                &sha256_hex(item.id.as_bytes())[..12]
            ));
            continue;
        }
        let acts = |purpose| {
            if review.approved(&item.id, purpose) {
                "yes"
            } else {
                "unapproved"
            }
        };
        let present = if !item.included {
            "external or withheld"
        } else if item.digest_scope.as_deref() == Some("member inside a supplier package") {
            "within supplier package"
        } else if item
            .sha256
            .as_deref()
            .is_some_and(|pin| files.values().any(|m| m.digest == pin))
        {
            "included"
        } else {
            "declared payload missing"
        };
        lines.push(format!("{} · {} · {} · license {} · {present}\nPrivate work {} · share project {} · bundle tool {} · send manufacturing data {}\nAffects {}",item.id,item.kind,item.revision,item.license,acts(Purpose::Private),acts(Purpose::Project),acts(Purpose::Bundle),acts(Purpose::Manufacture),item.affects.join(", ")));
    }
    for (path, file) in files.iter().skip(from).take(PAGE) {
        let ids = links.direct(path).map(label).collect::<Vec<_>>();
        lines.push(format!(
            "{} · {} · {} bytes · SHA-256 {} · {}",
            label(path),
            file.role.as_str(),
            file.bytes.len(),
            file.digest,
            if ids.is_empty() {
                "no linked declaration".to_owned()
            } else {
                ids.join(", ")
            }
        ));
    }
    Ok(lines.join("\n"))
}

pub(in crate::driver::ailuros_project) fn inventory_controls(
    w: &mut World,
    group: NodeIdx,
    v: &Rc<Castle>,
) {
    records::section(w, group, v, "Package inventory", |w, parent, v| {
        caption(
            w,
            parent,
            "Review declarations in Project → Dependencies. Each page lists up to ten dependencies and ten files. A permission alone gives no assurance of availability.",
        );
        let [page] = records::fields(w, parent, [("Inventory page", "1", 70.)]);
        records::show(w, parent, v, "Inventory and approved uses", move |w, s| {
            let page = records::string(w, page)
                .parse::<usize>()
                .map_err(|_| "Choose a positive page number.".to_owned())?;
            summary(s, page)
        });
        records::show(w, parent, v, "Proposed project contents", |_, s| {
            Ok(super::recipient_text(s))
        });
        records::show(w, parent, v, "Proposed project with tools", |_, s| {
            Ok(super::recipient_summary(s.recipient_with_tools(true)))
        });
    });
}
