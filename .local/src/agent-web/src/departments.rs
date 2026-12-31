//! Projects > Coverage and a product's department tabs, from `hub_core::departments`: the grid as
//! `departments::page` describes it (the page the hub TUI draws). `/api/coverage` is the grid (`cq`, `cs`, `csort`, `cdir`);
//! `/api/projects/{name}/departments` is one product's department tabs (the ones its type gets). Both narrow one kept read.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::{Path, Query};
use axum::Json;
use hub_core::departments::{self, page, Coverage, Paths, Product};
use hub_core::page::NeedGroup;
use hub_core::table::View;
use serde::{Deserialize, Serialize};

use crate::cache::{off, ReadCache};

/// One read probes every product's privacy, support and terms URLs; five minutes keeps a page
/// of clicks from re-probing them, and the TUI reads on its own.
const CACHE_SECS: u64 = 300;
/// Kept across a restart and warmed at start (`warm::kept`, `warm::rest`): cold, Coverage waited
/// 5.4 s on its URL probes after each landing (ar-8373).
pub(crate) static READ: ReadCache<Coverage, CACHE_SECS> = ReadCache::new("departments");

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct CoverageQuery {
    cq: String,
    cs: String,
    csort: String,
    cdir: String,
}

fn grid(c: &Coverage, q: &CoverageQuery) -> serde_json::Value {
    let view = View::new::<Product>(&q.cq, &q.cs, &q.csort, &q.cdir);
    serde_json::json!({ "page": [page::coverage_page(c, &view)] })
}

#[derive(Serialize)]
struct Tabs<'a> {
    product: Option<&'a Product>,
    /// Overview's Needs you groups for the departments (`Product::need_groups`).
    need_groups: Vec<NeedGroup>,
    /// Each department's needs that are not ok, by department id (`Product::open_needs`): the
    /// number on its inner tab.
    dept_needs: BTreeMap<String, usize>,
    /// The sum of `dept_needs` (`Product::open_total`): the number on the Departments tab.
    dept_total: usize,
    says: String,
}

/// One product's tabs; `says` tells why there are none (no type, or a store not read).
fn tabs<'a>(c: &'a Coverage, key: &str) -> Tabs<'a> {
    let product = c.product(key);
    let says = match (product, c.says.is_empty()) {
        (Some(_), _) => String::new(),
        (None, false) => c
            .says
            .iter()
            .map(hub_core::display::Shown::full)
            .collect::<Vec<_>>()
            .join(" "),
        (None, true) => format!("{key} has no department tabs: no type in project-map.json"),
    };
    let need_groups = product.map(Product::need_groups).unwrap_or_default();
    let dept_needs = product.map(Product::open_needs).unwrap_or_default();
    let dept_total = product.map_or(0, Product::open_total);
    Tabs {
        product,
        need_groups,
        dept_needs,
        dept_total,
        says,
    }
}

pub async fn current() -> Arc<Coverage> {
    // No product means the catalog read failed (its reason is in `says`): show that, and read
    // again next time; that read is cheap, as it probes nothing.
    let read = READ
        .get_if(
            (),
            async {
                off(|| departments::read(&hub_core::session_actions::System, &Paths::from_env()))
                    .await
            },
            |c| !c.products.is_empty(),
        )
        .await;
    // `off` fails only when the blocking task panicked; each store's own failure is in `says`.
    read.unwrap_or_else(|e| {
        Arc::new(Coverage {
            says: vec![hub_core::display::Shown::note(&format!(
                "{}: {e}",
                hub_core::reading::NOT_READ
            ))],
            ..Default::default()
        })
    })
}

pub async fn get(Query(q): Query<CoverageQuery>) -> Json<serde_json::Value> {
    Json(grid(&*current().await, &q))
}

pub async fn get_project(Path(name): Path<String>) -> Json<serde_json::Value> {
    let c = current().await;
    Json(serde_json::to_value(tabs(&c, &name)).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_core::departments::{Cell, Department, Dept};
    use hub_core::display::Shown;
    use hub_core::table::Row as _;

    fn coverage() -> Coverage {
        let departments: Vec<Department> = [
            ("analytics", "Analytics"),
            ("marketing", "Marketing"),
            ("legal", "Legal"),
        ]
        .into_iter()
        .map(|(id, title)| Department {
            id: id.into(),
            title: hub_core::display::Shown::name(title),
            ..Default::default()
        })
        .collect();
        let p = |name: &str, legal: Cell| Product {
            profile: "bnb".into(),
            project: name.into(),
            stage: "beta".into(),
            kind: "app".into(),
            stage_rank: Some(3),
            depts: departments
                .iter()
                .map(|d| Dept {
                    id: d.id.clone(),
                    title: Shown::title(d.title.full()),
                    cell: if d.id == "legal" { legal } else { Cell::Off },
                    ..Default::default()
                })
                .collect(),
        };
        Coverage {
            products: vec![p("listed", Cell::Red), p("quiet", Cell::Off)],
            departments: departments.clone(),
            red: 1,
            off: 9,
            ..Default::default()
        }
    }

    #[test]
    fn the_grid_narrows_by_state_and_links_each_cell_to_its_tab() {
        let c = coverage();
        let t = |q: &CoverageQuery| grid(&c, q)["page"][0]["parts"][0].clone();
        let all = t(&CoverageQuery::default());
        assert_eq!(all["rows"].as_array().unwrap().len(), 2);
        assert_eq!(all["head"]["says"]["text"], "1 red cell  |  9 off cells");
        let legal = Product::COLUMNS.iter().position(|c| *c == "legal").unwrap();
        assert_eq!(all["rows"][0]["cells"][legal]["v"], "red");
        assert_eq!(all["rows"][0]["cells"][legal]["tone"], "bad");
        let red = t(&CoverageQuery {
            cs: "red".into(),
            ..Default::default()
        });
        assert_eq!(red["rows"].as_array().unwrap().len(), 1);
        assert_eq!(
            red["rows"][0]["cells"][legal]["href"],
            "#projects/bnb%2Flisted%2Fdepartments%2Flegal"
        );
    }

    #[test]
    fn a_tab_read_names_its_product_or_says_why_it_has_none() {
        let c = coverage();
        assert_eq!(
            tabs(&c, "bnb/listed").product.map(|p| p.project.as_str()),
            Some("listed")
        );
        assert_eq!(
            tabs(&c, "listed").product.map(|p| p.project.as_str()),
            Some("listed")
        );
        let none = tabs(&c, "agent-runtime");
        assert!(none.product.is_none());
        assert!(none.says.contains("no department tabs"), "{}", none.says);
    }
}
