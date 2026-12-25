//! `cedr switch`: turn a whole product on or off on this machine, and show what is off where
//! (docs/switches.md).

use std::process::ExitCode;

use cedr_route::config::{load_local, machine_path};
use cedr_route::switches::{self, Ask, Product, Switches};
use clap::ValueEnum;
use serde_json::{Value, json};

use crate::Format;
use crate::settings::Settings;

#[derive(clap::Args)]
pub struct Args {
    /// The product to switch; without one, show them all
    #[arg(value_enum)]
    product: Option<ProductArg>,
    #[arg(value_enum, requires = "product")]
    to: Option<To>,
    #[arg(long, value_enum, default_value_t = Format::Text)]
    format: Format,
}

#[derive(Clone, Copy, ValueEnum)]
enum ProductArg {
    Route,
    Council,
    Compare,
    Bench,
}

impl From<ProductArg> for Product {
    fn from(p: ProductArg) -> Product {
        match p {
            ProductArg::Route => Product::Route,
            ProductArg::Council => Product::Council,
            ProductArg::Compare => Product::Compare,
            ProductArg::Bench => Product::Bench,
        }
    }
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum To {
    On,
    Off,
}

/// The switches here, asking the app as `ask` says. A routes file that is missing names no
/// organization; a broken one is an error, since what the organization has off is then unknown.
pub(crate) fn current(ask: Ask) -> Result<Switches, String> {
    let sync = match machine_path(None) {
        Ok(path) => load_local(&path).map_err(|e| e.to_string())?.sync,
        Err(_) => None,
    };
    let (switches, warning) = switches::load(sync.as_ref(), ask).map_err(|e| e.to_string())?;
    if let Some(w) = warning {
        eprintln!("cedr: {w}");
    }
    Ok(switches)
}

pub(crate) fn row(s: &Switches, product: Product) -> Value {
    json!({
        "product": product,
        "on": !s.is_off(product),
        "machine": !s.machine.contains(&product),
        "org": s.org.as_ref().map(|(org, off)| json!({"id": org, "on": !off.contains(&product)})),
    })
}

pub fn run(args: Args) -> Result<ExitCode, String> {
    let product = args.product.map(Product::from);
    if let (Some(product), Some(to)) = (product, args.to) {
        let mut settings = Settings::load();
        settings.set_switch(product.as_str(), to == To::On)?;
        settings.save()?;
    }
    let switches = current(Ask::Now)?;
    let shown: Vec<Product> = match product {
        Some(p) => vec![p],
        None => Product::ALL.to_vec(),
    };
    match args.format {
        Format::Json => {
            let rows: Vec<Value> = shown.iter().map(|p| row(&switches, *p)).collect();
            println!(
                "{}",
                serde_json::to_string_pretty(&rows).expect("rows serialize")
            );
        }
        Format::Text => {
            for p in shown {
                match switches.reason(p) {
                    Some(reason) => println!("{reason}"),
                    None => println!("{} is on", p.title()),
                }
                if args.to == Some(To::On)
                    && let Some(org) = switches.org_off(p)
                {
                    println!(
                        "  Only {org} can switch it back on: cedr.dev app, Settings, Products"
                    );
                }
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}
