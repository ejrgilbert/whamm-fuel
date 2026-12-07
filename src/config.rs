use std::fmt::{Display, Formatter};
use std::str::FromStr;
use clap::Parser;

/// `whamm-fuel` instruments a Wasm application to calculate its fuel.
#[derive(Debug, Parser)]
#[clap(author, version, about, long_about = None)]
pub struct FuelConfig {
    /// The path to the application Wasm module.
    #[arg(short, long, value_parser)]
    pub app: std::path::PathBuf,
    /// The initial amount of fuel allotted to the application for compute.
    pub fuel: u64,
    /// The path that the maximal slice Wasm module should be output to.
    #[arg(short = 'x', long, value_parser, default_value = "./output-max.wasm")]
    pub max: std::path::PathBuf,
    /// The path that the minimum slice Wasm module should be output to.
    #[arg(short = 'n', long, value_parser, default_value = "./output-min.wasm")]
    pub min: std::path::PathBuf,
    /// Whether the fuel computation should be "exact" or "approx"-imated.
    #[arg(short, long, value_parser)]
    pub comp_type: CompType,
    /// The per-operator fuel cost model. Not exposed on the CLI; programmatic
    /// callers can override it, otherwise the preset default is used.
    #[clap(skip)]
    pub op_cost: crate::cost::OperatorCost,
}

#[derive(Debug, Clone)]
pub enum CompType {
    Exact,
    Approx
}
impl Display for CompType {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}",
            match self {
                CompType::Exact => "exact",
                CompType::Approx => "approx"
            }
        )
    }
}
impl FromStr for CompType {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "exact" => Ok(CompType::Exact),
            "approx" => Ok(CompType::Approx),
            _ => Err(format!("Unknown comp type: {}", s))
        }
    }
}
