use clap::Parser;
use std::fmt::{Display, Formatter};
use std::str::FromStr;

/// `whamm-fuel` instruments a Wasm application to calculate its fuel.
#[derive(Debug, Parser)]
#[clap(author, version, about, long_about = None)]
pub struct FuelConfig {
    /// The path to the application Wasm module.
    #[arg(short, long, value_parser)]
    pub app: std::path::PathBuf,
    /// The initial amount of fuel allotted to the application for compute.
    pub fuel: i64,
    /// The path that the slice modules and Whamm scripts should be output to.
    #[arg(short, long, value_parser, default_value = "./")]
    pub out_path: std::path::PathBuf,
    /// The name of the file for the maximum slice's Wasm module and Whamm script.
    #[arg(short = 'x', long, value_parser, default_value = "output-max")]
    pub max: String,
    /// The name of the file for the minimum slice's Wasm module and Whamm script.
    #[arg(short = 'n', long, value_parser, default_value = "output-min")]
    pub min: String,
    /// Whether the fuel computation should be "exact" or "approx"-imated.
    #[arg(short, long, value_parser)]
    pub comp_type: CompType,
    /// Fuel charged once per function ACTIVATION, independent of the function's body.
    #[arg(long, value_parser, default_value_t = 1)]
    pub func_activation_cost: i64,
    /// Fuel charged ONCE at instantiation when the module has any active data segment.
    /// This is a flat cost independent of memory/data size.
    #[arg(long, value_parser, default_value_t = 16385)]
    pub mem_init_cost: i64,
    /// The per-operator fuel cost model. Not exposed on the CLI; programmatic
    /// callers can override it, otherwise the preset default is used.
    #[clap(skip)]
    pub op_cost: crate::cost::OperatorCost,
}

#[derive(Debug, Clone)]
pub enum CompType {
    Exact,
    Approx,
}
impl Display for CompType {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}",
            match self {
                CompType::Exact => "exact",
                CompType::Approx => "approx",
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
            _ => Err(format!("Unknown comp type: {}", s)),
        }
    }
}
