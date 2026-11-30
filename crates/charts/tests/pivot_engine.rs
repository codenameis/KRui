//! Phase 3 tests: BI DataPivotEngine aggregations, normalize, sort, transpose, drilldown, and views.

#![forbid(unsafe_code)]

use krui_charts::{
    AggFn, ChartOrientation, ChartTheme, DataPivotEngine, NormalizeMode, PivotCell,
    PivotChartController, PivotChartView, PivotFilter, PivotSpec, PivotTable, SeriesData,
    SortOrder,
};
use krui_ui_types::{PointerButton, PointerEvent, Size};

fn sample_sales_table() -> PivotTable {
    let mut t = PivotTable::new(&["Region", "Quarter", "Category", "Revenue"]);
    let rows = [
        ("APAC", "Q1", "SaaS", 100.0),
        ("APAC", "Q1", "HW", 50.0),
        ("APAC", "Q2", "SaaS", 200.0),
        ("APAC", "Q2", "HW", 100.0),
        ("EMEA", "Q1", "SaaS", 80.0),
        ("EMEA", "Q1", "HW", 40.0),
        ("EMEA", "Q2", "SaaS", 120.0),
        ("EMEA", "Q2", "HW", 60.0),
    ];
    for (r, q, c, v) in rows {
        t.push_row(vec![
            PivotCell::Text(r.to_string()),
            PivotCell::Text(q.to_string()),
            PivotCell::Text(c.to_string()),
            PivotCell::Number(v),
        ]);
    }
    t
}

#[test]
fn pivot_aggregations_sum_avg_count_min_max_median() {
    let tbl = sample_sales_table();
    let base_spec = PivotSpec {
        row_dims: vec!["Region".to_string()],
        col_dim: Some("Category".to_string()),
        value_field: "Revenue".to_string(),
        agg: AggFn::Sum,
        ..PivotSpec::default()
    };

    let sum_res = DataPivotEngine::evaluate(&tbl, &base_spec);
    assert_eq!(sum_res.row_labels, vec!["APAC", "EMEA"]);
    assert_eq!(sum_res.col_labels, vec!["SaaS", "HW"]);
    // APAC SaaS = 100 + 200 = 300; APAC HW = 150
    assert!((sum_res.cells[0][0] - 300.0).abs() < 1e-9);
    assert!((sum_res.cells[0][1] - 150.0).abs() < 1e-9);
    assert!((sum_res.grand_total - 750.0).abs() < 1e-9);

    let avg_res = DataPivotEngine::evaluate(
        &tbl,
        &PivotSpec {
            agg: AggFn::Avg,
            ..base_spec.clone()
        },
    );
    assert!((avg_res.cells[0][0] - 150.0).abs() < 1e-9);

    let cnt_res = DataPivotEngine::evaluate(
        &tbl,
        &PivotSpec {
            agg: AggFn::Count,
            ..base_spec.clone()
        },
    );
    assert!((cnt_res.cells[0][0] - 2.0).abs() < 1e-9);

    let min_res = DataPivotEngine::evaluate(
        &tbl,
        &PivotSpec {
            agg: AggFn::Min,
            ..base_spec.clone()
        },
    );
    assert!((min_res.cells[0][0] - 100.0).abs() < 1e-9);

    let max_res = DataPivotEngine::evaluate(
        &tbl,
        &PivotSpec {
            agg: AggFn::Max,
            ..base_spec.clone()
        },
    );
    assert!((max_res.cells[0][0] - 200.0).abs() < 1e-9);

    let med_res = DataPivotEngine::evaluate(
        &tbl,
        &PivotSpec {
            agg: AggFn::Median,
            ..base_spec
        },
    );
    assert!((med_res.cells[0][0] - 150.0).abs() < 1e-9);
}

#[test]
fn pivot_transpose_drilldown_filter_sort_normalize_and_views() {
    let tbl = sample_sales_table();
    let ctrl = PivotChartController::new(
        tbl,
        PivotSpec {
            row_dims: vec!["Region".to_string(), "Quarter".to_string()],
            col_dim: Some("Category".to_string()),
            value_field: "Revenue".to_string(),
            sort: SortOrder::ValueAsc,
            ..PivotSpec::default()
        },
        ChartTheme::light(),
    );
    // Initially ValueAsc -> EMEA (300) before APAC (450)
    let r0 = ctrl.result.get_untracked();
    assert_eq!(r0.row_labels, vec!["EMEA", "APAC"]);

    // Drill down -> Region / Quarter (4 rows)
    ctrl.drill_down();
    let r1 = ctrl.result.get_untracked();
    assert_eq!(r1.row_labels.len(), 4);
    assert!(r1.row_labels.iter().any(|l| l == "APAC / Q2"));

    // Transpose swaps Region <-> Category cleanly
    ctrl.roll_up();
    ctrl.transpose();
    let r2 = ctrl.result.get_untracked();
    assert_eq!(r2.col_labels, vec!["APAC", "EMEA"]);

    // PercentOfRow sums each row to 100%
    ctrl.set_normalize(NormalizeMode::PercentOfRow);
    let r3 = ctrl.result.get_untracked();
    for row in &r3.cells {
        let sum: f64 = row.iter().sum();
        assert!((sum - 100.0).abs() < 1e-6);
    }

    // Filter to EMEA only
    ctrl.set_filters(vec![PivotFilter {
        column: "Region".to_string(),
        allowed: vec!["EMEA".to_string()],
    }]);
    let r4 = ctrl.result.get_untracked();
    assert_eq!(r4.col_labels, vec!["EMEA"]);

    // Switch through all 7 ChartViews and render cleanly
    for view in [
        PivotChartView::GroupedBar,
        PivotChartView::StackedBar,
        PivotChartView::Stacked100Bar,
        PivotChartView::Line,
        PivotChartView::Area,
        PivotChartView::Heatmap,
        PivotChartView::Pie,
    ] {
        ctrl.set_view(view);
        let ctx = ctrl.chart.render_data_for_test(Size::new(640.0, 320.0));
        assert!(
            !ctx.commands().is_empty(),
            "view {:?} rendered empty commands",
            view
        );
    }

    // Verify Pie produces SeriesData::Pie
    assert!(ctrl
        .chart
        .dataset
        .with_untracked(|d| matches!(d.series.first(), Some(SeriesData::Pie(_)))));
}

#[test]
fn pivot_axis_flip_and_heatmap_y_categories_render_and_hit_test() {
    let tbl = sample_sales_table();
    let ctrl = PivotChartController::new(
        tbl,
        PivotSpec {
            row_dims: vec!["Region".to_string()],
            col_dim: Some("Category".to_string()),
            value_field: "Revenue".to_string(),
            ..PivotSpec::default()
        },
        ChartTheme::light(),
    );
    assert!(!ctrl.axis_flipped.get_untracked());
    ctrl.toggle_axis_flip();
    assert!(ctrl.axis_flipped.get_untracked());
    assert_eq!(
        ctrl.chart.spec.with_untracked(|s| s.orientation),
        ChartOrientation::Horizontal
    );
    for view in [
        PivotChartView::GroupedBar,
        PivotChartView::StackedBar,
        PivotChartView::Line,
        PivotChartView::Area,
        PivotChartView::Heatmap,
    ] {
        ctrl.set_view(view);
        let ctx = ctrl.chart.render_data_for_test(Size::new(640.0, 320.0));
        assert!(!ctx.commands().is_empty());
    }
    let y_cats = ctrl.chart.spec.with_untracked(|s| s.y_categories.clone());
    assert_eq!(y_cats, vec!["APAC".to_string(), "EMEA".to_string()]);
    ctrl.chart.on_pointer_down.call(PointerEvent {
        local_x: 300.0,
        local_y: 160.0,
        button: PointerButton::Primary,
        click_count: 1,
        ..PointerEvent::default()
    });
    assert!(ctrl.chart.tooltip_visible.get_untracked());
}
