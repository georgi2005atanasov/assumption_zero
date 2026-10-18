//! Strategy parameters and validation.

#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub book_levels: usize,
    pub ofi_window: usize,
    pub trade_flow_window_ns: i64,
    pub volatility_window_ns: i64,
    pub momentum_window_ns: i64,
    pub liquidity_window_ns: i64,
    pub momentum_scale_ticks: f64,
    pub volatility_scale_ticks: f64,
    pub adverse_scale_ticks: f64,
    pub micro_weight: f64,
    pub mli_weight: f64,
    pub ofi_weight: f64,
    pub trade_flow_weight: f64,
    pub momentum_weight: f64,
    pub max_fair_shift_ticks: f64,
    pub max_inventory_skew_ticks: f64,
    pub base_half_spread_ticks: f64,
    pub volatility_spread_weight_ticks: f64,
    pub liquidity_spread_weight_ticks: f64,
    pub adverse_spread_weight_ticks: f64,
    pub inventory_spread_weight_ticks: f64,
    pub base_quantity: i64,
    pub min_risk_size_factor: f64,
    pub min_edge_ticks: i64,
    pub minimum_replace_move_ticks: i64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            book_levels: 10,
            ofi_window: 100,
            trade_flow_window_ns: 500_000_000,
            volatility_window_ns: 1_000_000_000,
            momentum_window_ns: 5_000_000_000,
            liquidity_window_ns: 1_000_000_000,
            momentum_scale_ticks: 10.0,
            volatility_scale_ticks: 5.0,
            adverse_scale_ticks: 5.0,
            micro_weight: 1.0,
            mli_weight: 1.0,
            ofi_weight: 1.0,
            trade_flow_weight: 1.0,
            momentum_weight: 1.0,
            max_fair_shift_ticks: 2.0,
            max_inventory_skew_ticks: 2.0,
            base_half_spread_ticks: 2.0,
            volatility_spread_weight_ticks: 1.0,
            liquidity_spread_weight_ticks: 1.0,
            adverse_spread_weight_ticks: 1.0,
            inventory_spread_weight_ticks: 1.0,
            base_quantity: 1_000,
            min_risk_size_factor: 0.25,
            min_edge_ticks: 1,
            minimum_replace_move_ticks: 2,
        }
    }
}

impl Config {
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            (1..=5000).contains(&self.book_levels)
                && (1..=8192).contains(&self.ofi_window)
                && self.trade_flow_window_ns > 0
                && self.volatility_window_ns > 0
                && self.momentum_window_ns > 0
                && self.liquidity_window_ns > 0
                && self.momentum_scale_ticks > 0.0
                && self.volatility_scale_ticks > 0.0
                && self.adverse_scale_ticks > 0.0
                && self.base_half_spread_ticks > 0.0
                && self.base_quantity > 0
                && self.min_risk_size_factor > 0.0
                && self.min_risk_size_factor <= 1.0
                && self.min_edge_ticks >= 0
                && self.minimum_replace_move_ticks >= 1
                && self.micro_weight >= 0.0
                && self.mli_weight >= 0.0
                && self.ofi_weight >= 0.0
                && self.trade_flow_weight >= 0.0
                && self.momentum_weight >= 0.0
                && self.micro_weight
                    + self.mli_weight
                    + self.ofi_weight
                    + self.trade_flow_weight
                    + self.momentum_weight
                    > 0.0,
            "invalid hot configuration"
        );
        Ok(())
    }
}
