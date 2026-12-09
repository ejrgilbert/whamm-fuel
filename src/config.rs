use clap::Parser;
use std::fmt::{Display, Formatter};
use std::str::FromStr;

pub const DEFAULT_FUNC_ACTIVATION_COST: i64 = 1;
pub const DEFAULT_MEM_INIT_COST: i64 = 16385;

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
    #[arg(long, value_parser, default_value_t = DEFAULT_FUNC_ACTIVATION_COST)]
    pub func_activation_cost: i64,
    /// Fuel charged ONCE at instantiation when the module has any active data segment.
    /// This is a flat cost independent of memory/data size.
    #[arg(long, value_parser, default_value_t = DEFAULT_MEM_INIT_COST)]
    pub mem_init_cost: i64,
    /// The per-operator fuel cost model. Not exposed on the CLI; programmatic
    /// callers can override it, otherwise the preset default is used.
    #[clap(skip)]
    pub op_cost: crate::cost::OperatorCost,
}
impl Default for FuelConfig {
    fn default() -> Self {
        Self {
            app: std::path::PathBuf::new(),
            fuel: 0,
            out_path: "./".into(),
            max: "output-max".into(),
            min: "output-min".into(),
            comp_type: CompType::default(),
            func_activation_cost: DEFAULT_FUNC_ACTIVATION_COST,
            mem_init_cost: DEFAULT_MEM_INIT_COST,
            op_cost: crate::cost::OperatorCost::default(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum CompType {
    Exact,
    Approx,
}
impl Default for CompType {
    fn default() -> Self {
        Self::Exact
    }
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
