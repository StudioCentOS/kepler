//! What a machine costs, read from Google's own price list.
//!
//! No figure is written here: a price that the list does not give, or gives twice, is no price, and a
//! machine without a price cannot be made.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;

/// Compute Engine in the price list of Google Cloud.
const COMPUTE_SERVICE: &str = "6F81-5844-456A";
pub const CURRENCY: &str = "EUR";
const KEPT_FOR: Duration = Duration::from_secs(6 * 3600);
/// The hours Google counts in a month.
pub const HOURS_IN_A_MONTH: f64 = 730.0;

/// The machine families whose vCPU and memory have a line of their own in the list.
const FAMILIES: &[(&str, &str)] = &[
    ("e2", "E2 Instance"),
    ("n1", "N1 Predefined Instance"),
    ("n2", "N2 Instance"),
    ("n2d", "N2D AMD Instance"),
    ("t2d", "T2D AMD Instance"),
    ("c3", "C3 Instance"),
    ("g2", "G2 Instance"),
    ("a2", "A2 Instance"),
];

/// A machine that shares its vCPU pays for a part of one.
const SHARED: &[(&str, f64)] = &[("e2-micro", 0.25), ("e2-small", 0.5), ("e2-medium", 1.0)];

const GPUS: &[(&str, &str)] = &[
    ("nvidia-tesla-t4", "Nvidia Tesla T4 GPU"),
    ("nvidia-tesla-p4", "Nvidia Tesla P4 GPU"),
    ("nvidia-tesla-p100", "Nvidia Tesla P100 GPU"),
    ("nvidia-tesla-v100", "Nvidia Tesla V100 GPU"),
    ("nvidia-l4", "Nvidia L4 GPU"),
    ("nvidia-tesla-a100", "Nvidia Tesla A100 GPU"),
    ("nvidia-a100-80gb", "Nvidia Tesla A100 80GB GPU"),
];

const DISKS: &[(&str, &str)] = &[
    ("pd-standard", "Storage PD Capacity"),
    ("pd-balanced", "Balanced PD Capacity"),
    ("pd-ssd", "SSD backed PD Capacity"),
];

fn named(table: &[(&str, &'static str)], key: &str) -> Option<&'static str> {
    table
        .iter()
        .find(|(name, _)| *name == key)
        .map(|(_, label)| *label)
}

pub fn family(machine_type: &str) -> &str {
    machine_type.split('-').next().unwrap_or(machine_type)
}

pub fn knows_machine(machine_type: &str, shared: bool) -> bool {
    named(FAMILIES, family(machine_type)).is_some()
        && (!shared || SHARED.iter().any(|(name, _)| *name == machine_type))
}

pub fn knows_gpu(gpu: &str) -> bool {
    named(GPUS, gpu).is_some()
}

pub fn knows_disk(disk_type: &str) -> bool {
    named(DISKS, disk_type).is_some()
}

/// One line of the list, cut to what a machine needs.
#[derive(Debug, Clone, PartialEq)]
pub struct Price {
    pub description: String,
    pub spot: bool,
    pub regions: Vec<String>,
    pub unit: String,
    pub amount: f64,
}

/// The lines of one page of the list that can price a machine.
pub fn read_page(page: &Value) -> Vec<Price> {
    let text = |value: &Value, at: &str| {
        value
            .pointer(at)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let skus = page.get("skus").and_then(Value::as_array);
    skus.into_iter()
        .flatten()
        .filter_map(|sku| {
            let description = text(sku, "/description");
            let useful = [" Instance Core", " Instance Ram", " GPU", "PD Capacity"];
            if !useful.iter().any(|word| description.contains(word)) {
                return None;
            }
            let spot = match text(sku, "/category/usageType").as_str() {
                "OnDemand" => false,
                "Preemptible" => true,
                _ => return None,
            };
            let expression = sku.pointer("/pricingInfo/0/pricingExpression")?;
            // The first step can be a free allowance: the last one is what is paid.
            let paid = expression.get("tieredRates")?.as_array()?.last()?;
            let units: f64 = text(paid, "/unitPrice/units").parse().unwrap_or(0.0);
            let nanos = paid
                .pointer("/unitPrice/nanos")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let regions = sku.get("serviceRegions").and_then(Value::as_array)?;
            Some(Price {
                description,
                spot,
                regions: regions
                    .iter()
                    .filter_map(|region| region.as_str().map(str::to_string))
                    .collect(),
                unit: text(expression, "/usageUnit"),
                amount: units + nanos / 1e9,
            })
        })
        .filter(|price| price.amount > 0.0)
        .collect()
}

/// The price of one thing in a region. Two lines that disagree name none.
fn find(list: &[Price], what: &str, region: &str, spot: bool, unit: &str) -> Result<f64, String> {
    let mut found = list.iter().filter(|price| {
        let name = price.description.as_str();
        let name = name.strip_prefix("Spot Preemptible ").unwrap_or(name);
        price.spot == spot
            && price.unit == unit
            && name
                .strip_prefix(what)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
            && price.regions.iter().any(|name| name == region)
    });
    let none = || {
        format!("Google's price list has no single price for \"{what}\" in {region}, so Kepler does not make this machine.")
    };
    let first = found.next().ok_or_else(none)?.amount;
    if found.any(|other| (other.amount - first).abs() > f64::EPSILON) {
        return Err(none());
    }
    Ok(first)
}

/// What is asked to the list.
#[derive(Debug, Clone)]
pub struct Order<'a> {
    pub machine_type: &'a str,
    pub cpus: f64,
    pub memory_gb: f64,
    pub shared: bool,
    pub gpu: Option<(&'a str, u32)>,
    pub disk_type: &'a str,
    pub disk_gb: u32,
    pub region: &'a str,
    pub spot: bool,
}

#[derive(Debug, Clone, Serialize, ToSchema, PartialEq)]
pub struct PriceLine {
    pub label: String,
    pub hourly: f64,
}

/// The part that is paid also while the machine is stopped.
pub fn is_disk(line: &PriceLine) -> bool {
    line.label.starts_with("Disk, ")
}

pub fn price(list: &[Price], order: &Order) -> Result<Vec<PriceLine>, String> {
    let unknown = |what: &str| format!("Kepler does not know how Google prices {what}.");
    let family =
        named(FAMILIES, family(order.machine_type)).ok_or_else(|| unknown(order.machine_type))?;
    let cpus = if order.shared {
        SHARED
            .iter()
            .find(|(name, _)| *name == order.machine_type)
            .map(|(_, part)| *part)
            .ok_or_else(|| unknown(order.machine_type))?
    } else {
        order.cpus
    };
    let find = |what: &str, spot: bool, unit: &str| find(list, what, order.region, spot, unit);
    let machine = cpus * find(&format!("{family} Core"), order.spot, "h")?
        + order.memory_gb * find(&format!("{family} Ram"), order.spot, "GiBy.h")?;
    let mut lines = vec![PriceLine {
        label: format!("Machine {}", order.machine_type),
        hourly: machine,
    }];
    if let Some((gpu, count)) = order.gpu {
        let name = named(GPUS, gpu).ok_or_else(|| unknown(gpu))?;
        lines.push(PriceLine {
            label: format!("{count} x {}", name.trim_end_matches(" GPU")),
            hourly: f64::from(count) * find(name, order.spot, "h")?,
        });
    }
    let disk = named(DISKS, order.disk_type).ok_or_else(|| unknown(order.disk_type))?;
    lines.push(PriceLine {
        label: format!("Disk, {} GB, paid also while stopped", order.disk_gb),
        hourly: f64::from(order.disk_gb) * find(disk, false, "GiBy.mo")? / HOURS_IN_A_MONTH,
    });
    Ok(lines)
}

/// When the list was read, and the list.
type Kept = (Instant, Arc<Vec<Price>>);

/// The list is the same for everybody, so one copy serves every organization.
#[derive(Clone, Default)]
pub struct PriceList(Arc<Mutex<Option<Kept>>>);

impl PriceList {
    pub fn kept(&self) -> Option<Arc<Vec<Price>>> {
        let guard = self.0.lock().unwrap_or_else(|error| error.into_inner());
        guard
            .as_ref()
            .filter(|(at, _)| at.elapsed() < KEPT_FOR)
            .map(|(_, list)| list.clone())
    }

    pub fn keep(&self, list: Vec<Price>) -> Arc<Vec<Price>> {
        let list = Arc::new(list);
        let mut guard = self.0.lock().unwrap_or_else(|error| error.into_inner());
        *guard = Some((Instant::now(), list.clone()));
        list
    }
}

pub fn list_address(billing: &str) -> String {
    format!("{billing}/services/{COMPUTE_SERVICE}/skus?currencyCode={CURRENCY}&pageSize=5000")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(description: &str, spot: bool, unit: &str, amount: f64) -> Price {
        Price {
            description: description.to_string(),
            spot,
            regions: vec!["europe-west4".to_string()],
            unit: unit.to_string(),
            amount,
        }
    }

    fn list() -> Vec<Price> {
        vec![
            line(
                "N1 Predefined Instance Core running in EMEA",
                false,
                "h",
                0.03,
            ),
            line(
                "N1 Predefined Instance Ram running in EMEA",
                false,
                "GiBy.h",
                0.004,
            ),
            line("Nvidia Tesla T4 GPU running in EMEA", false, "h", 0.35),
            line(
                "Nvidia Tesla T4 GPU attached to Spot Preemptible VMs running in EMEA",
                true,
                "h",
                0.11,
            ),
            line(
                "Spot Preemptible N1 Predefined Instance Core running in EMEA",
                true,
                "h",
                0.006,
            ),
            line(
                "Spot Preemptible N1 Predefined Instance Ram running in EMEA",
                true,
                "GiBy.h",
                0.001,
            ),
            line(
                "Balanced PD Capacity in Netherlands",
                false,
                "GiBy.mo",
                0.10,
            ),
            line("E2 Instance Core running in Netherlands", false, "h", 0.02),
            line(
                "E2 Instance Ram running in Netherlands",
                false,
                "GiBy.h",
                0.003,
            ),
        ]
    }

    fn order() -> Order<'static> {
        Order {
            machine_type: "n1-standard-8",
            cpus: 8.0,
            memory_gb: 30.0,
            shared: false,
            gpu: Some(("nvidia-tesla-t4", 1)),
            disk_type: "pd-balanced",
            disk_gb: 146,
            region: "europe-west4",
            spot: false,
        }
    }

    fn hourly(lines: &[PriceLine]) -> f64 {
        lines.iter().map(|line| line.hourly).sum()
    }

    #[test]
    fn the_price_is_the_sum_of_machine_gpu_and_disk() {
        let lines = price(&list(), &order()).unwrap();
        assert_eq!(lines.len(), 3);
        assert!((hourly(&lines) - (0.24 + 0.12 + 0.35 + 0.02)).abs() < 1e-9);
        let spot = price(
            &list(),
            &Order {
                spot: true,
                ..order()
            },
        )
        .unwrap();
        assert!((hourly(&spot) - (0.048 + 0.03 + 0.11 + 0.02)).abs() < 1e-9);
    }

    #[test]
    fn a_shared_vcpu_pays_its_part() {
        let small = Order {
            machine_type: "e2-micro",
            cpus: 2.0,
            memory_gb: 1.0,
            shared: true,
            gpu: None,
            ..order()
        };
        let lines = price(&list(), &small).unwrap();
        assert!((lines[0].hourly - (0.005 + 0.003)).abs() < 1e-9);
    }

    #[test]
    fn what_the_list_does_not_say_is_not_guessed() {
        let elsewhere = Order {
            region: "us-east1",
            ..order()
        };
        assert!(price(&list(), &elsewhere).is_err());
        let unknown = Order {
            machine_type: "m3-ultramem-32",
            ..order()
        };
        assert!(price(&list(), &unknown).is_err());
        let mut twice = list();
        twice.push(line(
            "Nvidia Tesla T4 GPU in another list",
            false,
            "h",
            0.90,
        ));
        assert!(price(&twice, &order()).is_err());
    }

    #[test]
    fn a_page_of_the_list_gives_the_paid_step_and_leaves_commitments_out() {
        let sku = |usage: &str| {
            serde_json::json!({
                "description": "E2 Instance Core running in Netherlands",
                "category": { "usageType": usage },
                "serviceRegions": ["europe-west4"],
                "pricingInfo": [{ "pricingExpression": { "usageUnit": "h", "tieredRates": [
                    { "startUsageAmount": 0, "unitPrice": { "units": "0", "nanos": 0 } },
                    { "startUsageAmount": 30, "unitPrice": { "units": "1", "nanos": 250000000 } }
                ] } }]
            })
        };
        let page = serde_json::json!({ "skus": [sku("OnDemand"), sku("Commit1Yr")] });
        let list = read_page(&page);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].amount, 1.25);
    }
}
