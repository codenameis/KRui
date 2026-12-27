//! Series visual style presets derived from [`PivotChartView`].

use crate::ids::{BarMode, MarkerShape, MarkerVisibility, StrokeColor};
use crate::pivot_model::PivotChartView;
use crate::style::{AreaStyle, BarStyle, LineStyle, PointMarker, SeriesStyle};

pub(super) fn series_style_for_pivot_view(view: PivotChartView, c_idx: usize) -> SeriesStyle {
    match view {
        PivotChartView::GroupedBar => SeriesStyle::Bar(BarStyle {
            color: StrokeColor::ThemePalette(c_idx),
            mode: BarMode::Grouped,
            ..BarStyle::default()
        }),
        PivotChartView::StackedBar => SeriesStyle::Bar(BarStyle {
            color: StrokeColor::ThemePalette(c_idx),
            mode: BarMode::Stacked,
            ..BarStyle::default()
        }),
        PivotChartView::Stacked100Bar => SeriesStyle::Bar(BarStyle {
            color: StrokeColor::ThemePalette(c_idx),
            mode: BarMode::Stacked100Pct,
            ..BarStyle::default()
        }),
        PivotChartView::Line => SeriesStyle::Line(LineStyle {
            color: StrokeColor::ThemePalette(c_idx),
            marker: PointMarker {
                shape: MarkerShape::Circle,
                radius: 4.0,
                visibility: MarkerVisibility::Always,
                ..PointMarker::default()
            },
            ..LineStyle::default()
        }),
        PivotChartView::Area | PivotChartView::Heatmap | PivotChartView::Pie => {
            SeriesStyle::Area(AreaStyle {
                color: StrokeColor::ThemePalette(c_idx),
                fill_alpha: 0.24,
                marker: PointMarker {
                    shape: MarkerShape::Circle,
                    radius: 3.5,
                    visibility: MarkerVisibility::Always,
                    ..PointMarker::default()
                },
                ..AreaStyle::default()
            })
        }
    }
}
