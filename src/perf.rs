//! Phase timing behind `VXPERF=1` (development only): phases accumulate per item and phase
//! name; `dump()` prints the totals to stderr at exit. Without the variable nothing is timed
//! and nothing prints.

use std::cell::RefCell;
use std::sync::{Mutex, OnceLock};

static ENABLED: OnceLock<bool> = OnceLock::new();
static ACC: Mutex<Vec<(String, u128)>> = Mutex::new(Vec::new());

/// True when `VXPERF` is set: every `add` records, `dump` prints.
pub fn on() -> bool {
    *ENABLED.get_or_init(|| std::env::var_os("VXPERF").is_some())
}

thread_local! {
    /// The item (input stem) whose phases are being recorded; empty outside a row.
    static CURRENT: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Names the item the next phases belong to (`""` outside a row).
pub fn set_item(name: &str) {
    CURRENT.with(|c| *c.borrow_mut() = name.to_string());
}

/// Records `ns` nanos under `phase`, prefixed with the current item when there is one.
pub fn add(phase: &str, ns: u128) {
    let item = CURRENT.with(|c| c.borrow().clone());
    let key = if item.is_empty() { phase.to_string() } else { format!("{item}/{phase}") };
    if let Ok(mut a) = ACC.lock() {
        a.push((key, ns));
    }
}

/// Times `f` under `phase` and returns its value. Only when `VXPERF` is set; otherwise just `f`.
#[macro_export]
macro_rules! perf {
    ($phase:expr, $body:expr) => {
        if $crate::perf::on() {
            let __t = ::std::time::Instant::now();
            let __v = $body;
            $crate::perf::add($phase, __t.elapsed().as_nanos());
            __v
        } else {
            $body
        }
    };
}

/// Prints the accumulated phase totals (descending) to stderr. Called by main at exit.
pub fn dump() {
    if !on() {
        return;
    }
    let mut agg: std::collections::BTreeMap<String, u128> = std::collections::BTreeMap::new();
    if let Ok(a) = ACC.lock() {
        for (k, ns) in a.iter() {
            *agg.entry(k.clone()).or_insert(0) += *ns;
        }
    }
    let mut v: Vec<(String, u128)> = agg.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1));
    for (k, ns) in &v {
        eprintln!("VXPERF {k}: {:.1} ms", *ns as f64 / 1e6);
    }
}