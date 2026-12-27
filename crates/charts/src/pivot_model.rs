//! Relational BI pivot table storage, aggregation functions, and pivot view configuration.

/// Typed scalar cell inside a relational [`PivotTable`].
#[derive(Clone, Debug, PartialEq)]
pub enum PivotCell {
    /// Categorical dimension string.
    Text(String),
    /// Numeric measure value.
    Number(f64),
}

impl PivotCell {
    /// Returns string representation (formatting numbers concisely when used as a dimension).
    pub fn as_dim_str(&self) -> String {
        match self {
            Self::Text(s) => s.clone(),
            Self::Number(v) => format!("{v}"),
        }
    }

    /// Extracts finite numeric measure if `Number`, or `None`.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Number(v) if v.is_finite() => Some(*v),
            Self::Text(s) => s.trim().parse::<f64>().ok().filter(|v| v.is_finite()),
            _ => None,
        }
    }
}

/// Column-named relational table backing [`crate::DataPivotEngine`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PivotTable {
    /// Ordered column headers.
    pub columns: Vec<String>,
    /// Row records aligned with `columns`.
    pub rows: Vec<Vec<PivotCell>>,
}

impl PivotTable {
    /// Creates an empty table with column headers `cols`.
    pub fn new(cols: &[&str]) -> Self {
        Self {
            columns: cols.iter().map(|s| (*s).to_string()).collect(),
            rows: Vec::new(),
        }
    }

    /// Appends a single record row.
    pub fn push_row(&mut self, cells: Vec<PivotCell>) {
        self.rows.push(cells);
    }

    /// Looks up the column index matching `name`.
    pub fn col_index(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|c| c == name)
    }
}

/// Cell aggregation operator for BI pivot grouping.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AggFn {
    /// Arithmetic sum of non-null measures.
    #[default]
    Sum,
    /// Arithmetic mean (`sum / count`).
    Avg,
    /// Matching row count.
    Count,
    /// Minimum finite measure.
    Min,
    /// Maximum finite measure.
    Max,
    /// 50th percentile median over matching cell values.
    Median,
}

impl AggFn {
    /// Display label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Sum => "Sum",
            Self::Avg => "Avg",
            Self::Count => "Count",
            Self::Min => "Min",
            Self::Max => "Max",
            Self::Median => "Median",
        }
    }

    /// Converts UI selector code (`0..=5`) into [`AggFn`].
    pub const fn from_code(code: i32) -> Self {
        match code {
            1 => Self::Avg,
            2 => Self::Count,
            3 => Self::Min,
            4 => Self::Max,
            5 => Self::Median,
            _ => Self::Sum,
        }
    }
}

/// Deterministic ordering of pivot output rows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SortOrder {
    /// Preserves insertion discovery order.
    #[default]
    None,
    /// Sorts row keys ascending alphabetically.
    LabelAsc,
    /// Sorts row keys descending alphabetically.
    LabelDesc,
    /// Sorts rows ascending by total cell sum.
    ValueAsc,
    /// Sorts rows descending by total cell sum.
    ValueDesc,
}

/// Optional cell normalization applied after aggregation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum NormalizeMode {
    /// Raw aggregated values.
    #[default]
    None,
    /// Percentage of each row's total (`0..=100%`).
    PercentOfRow,
    /// Percentage of matrix grand total (`0..=100%`).
    PercentOfTotal,
}

impl NormalizeMode {
    /// Short display label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::None => "Raw",
            Self::PercentOfRow => "% Row",
            Self::PercentOfTotal => "% Total",
        }
    }

    /// Converts UI selector code (`0..=2`).
    pub const fn from_code(code: i32) -> Self {
        match code {
            1 => Self::PercentOfRow,
            2 => Self::PercentOfTotal,
            _ => Self::None,
        }
    }
}

/// Inclusion filter matching rows where `column` belongs to `allowed`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PivotFilter {
    /// Filter target column header.
    pub column: String,
    /// Non-empty set of allowed text values (empty `allowed` disables the filter).
    pub allowed: Vec<String>,
}

/// Chart visualization type rendered from a [`crate::PivotResult`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PivotChartView {
    /// Side-by-side grouped category bars.
    #[default]
    GroupedBar,
    /// Vertically stacked bars.
    StackedBar,
    /// 100% normalized stacked bars.
    Stacked100Bar,
    /// Multi-series trend lines.
    Line,
    /// Multi-series filled area curves.
    Area,
    /// 2D color-ramped matrix heatmap.
    Heatmap,
    /// Row-total Donut/Pie breakdown.
    Pie,
}

impl PivotChartView {
    /// Display name.
    pub const fn label(self) -> &'static str {
        match self {
            Self::GroupedBar => "Grouped Bar",
            Self::StackedBar => "Stacked Bar",
            Self::Stacked100Bar => "Stacked 100%",
            Self::Line => "Line",
            Self::Area => "Area",
            Self::Heatmap => "Heatmap",
            Self::Pie => "Pie / Donut",
        }
    }

    /// Converts UI selector code (`0..=6`).
    pub const fn from_code(code: i32) -> Self {
        match code {
            1 => Self::StackedBar,
            2 => Self::Stacked100Bar,
            3 => Self::Line,
            4 => Self::Area,
            5 => Self::Heatmap,
            6 => Self::Pie,
            _ => Self::GroupedBar,
        }
    }
}

/// Declarative pivot query configuration.
#[derive(Clone, Debug, PartialEq)]
pub struct PivotSpec {
    /// Hierarchical row grouping dimensions (e.g., `["Region", "Quarter"]`).
    pub row_dims: Vec<String>,
    /// Optional column split dimension spawning auto-named chart series.
    pub col_dim: Option<String>,
    /// Numeric measure column aggregated per cell.
    pub value_field: String,
    /// Aggregation operator (`Sum`, `Avg`, `Count`, `Min`, `Max`, `Median`).
    pub agg: AggFn,
    /// Active row inclusion filters.
    pub filters: Vec<PivotFilter>,
    /// Output row ordering.
    pub sort: SortOrder,
    /// Post-aggregation percentage normalization.
    pub normalize: NormalizeMode,
    /// Active hierarchical drilldown depth (`0` = primary dimension only).
    pub drill_depth: usize,
    /// Target visual chart type.
    pub view: PivotChartView,
    /// Axis orientation (`Vertical` upright vs X↔Y `Horizontal` flipped).
    pub orientation: crate::ids::ChartOrientation,
}

impl Default for PivotSpec {
    fn default() -> Self {
        Self {
            row_dims: Vec::new(),
            col_dim: None,
            value_field: String::new(),
            agg: AggFn::Sum,
            filters: Vec::new(),
            sort: SortOrder::None,
            normalize: NormalizeMode::None,
            drill_depth: 0,
            view: PivotChartView::GroupedBar,
            orientation: crate::ids::ChartOrientation::Vertical,
        }
    }
}

impl PivotSpec {
    /// Swaps primary row dimension ↔ column dimension (`1-click Transpose`).
    pub fn transpose(&mut self) {
        if self.row_dims.is_empty() {
            if let Some(prev_col) = self.col_dim.take() {
                self.row_dims.push(prev_col);
                self.drill_depth = 0;
            }
            return;
        }
        if self.col_dim.is_none() && self.row_dims.len() == 1 {
            return;
        }
        let prev_row = self.row_dims[0].clone();
        if let Some(prev_col) = self.col_dim.take() {
            self.row_dims[0] = prev_col;
            self.col_dim = Some(prev_row);
        } else if self.row_dims.len() >= 2 {
            let promoted = self.row_dims.remove(1);
            self.row_dims[0] = promoted;
            self.col_dim = Some(prev_row);
        }
        self.drill_depth = self.drill_depth.min(self.row_dims.len().saturating_sub(1));
    }
}
