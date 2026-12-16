//! Preview interpreter `Registry` & `Value` conversions (`preview` feature only).

use crate::chart3d_controller::Chart3dController;
use crate::controller::ChartController;
use crate::pivot_controller::PivotChartController;
use crate::tooltip::{LegendItem, TooltipItem};
use krui_ui_types::registry::{
    CallError, DynSignal, IntoRegistryValue, Registry, RegistryFieldExt, TryFromRegistryValue,
    Value,
};
use std::rc::Rc;

impl Registry for LegendItem {
    fn get(&self, path: &str) -> Option<Value> {
        match path {
            "id" => Some(Value::Int(self.id as i64)),
            "name" => Some(Value::Str(self.name.clone())),
            "color_css" => Some(Value::Str(self.color_css.clone())),
            "visible" => Some(Value::Bool(self.visible)),
            _ => None,
        }
    }

    fn signal(&self, _path: &str) -> Option<DynSignal> {
        None
    }

    fn call(&self, name: &str, _args: &[Value]) -> Result<Value, CallError> {
        Err(CallError::UnknownMethod(name.to_string()))
    }
}

impl IntoRegistryValue for LegendItem {
    fn into_registry_value(self) -> Value {
        Value::Record(Rc::new(self))
    }
}

impl TryFromRegistryValue for LegendItem {
    fn try_from_registry_value(_value: &Value) -> Option<Self> {
        None
    }
}

impl Registry for TooltipItem {
    fn get(&self, path: &str) -> Option<Value> {
        match path {
            "id" => Some(Value::Int(self.id as i64)),
            "label" => Some(Value::Str(self.label.clone())),
            "value" => Some(Value::Str(self.value.clone())),
            "color_css" => Some(Value::Str(self.color_css.clone())),
            _ => None,
        }
    }

    fn signal(&self, _path: &str) -> Option<DynSignal> {
        None
    }

    fn call(&self, name: &str, _args: &[Value]) -> Result<Value, CallError> {
        Err(CallError::UnknownMethod(name.to_string()))
    }
}

impl IntoRegistryValue for TooltipItem {
    fn into_registry_value(self) -> Value {
        Value::Record(Rc::new(self))
    }
}

impl TryFromRegistryValue for TooltipItem {
    fn try_from_registry_value(_value: &Value) -> Option<Self> {
        None
    }
}

impl Registry for ChartController {
    fn get(&self, path: &str) -> Option<Value> {
        match path {
            "data_draw" => Some(Value::CanvasDraw(self.data_draw.clone())),
            "overlay_draw" => Some(Value::CanvasDraw(self.overlay_draw.clone())),
            "on_pointer_down" => Some(Value::PointerHandler(self.on_pointer_down.clone())),
            "on_pointer_move" => Some(Value::PointerHandler(self.on_pointer_move.clone())),
            "on_pointer_up" => Some(Value::PointerHandler(self.on_pointer_up.clone())),
            "on_wheel" => Some(Value::WheelHandler(self.on_wheel.clone())),
            "legend_items" => Some(self.legend_items.get().into_registry_value()),
            "tooltip_visible" => Some(Value::Bool(self.tooltip_visible.get())),
            "tooltip_opacity" => Some(Value::Float(self.tooltip_opacity.get() as f64)),
            "tooltip_x" => Some(Value::Float(self.tooltip_x.get() as f64)),
            "tooltip_y" => Some(Value::Float(self.tooltip_y.get() as f64)),
            "tooltip_title" => Some(Value::Str(self.tooltip_title.get())),
            "tooltip_items" => Some(self.tooltip_items.get().into_registry_value()),
            "docked_summary" => Some(Value::Str(self.docked_summary.get())),
            "viewport_status" => Some(Value::Str(self.viewport_status.get())),
            _ => None,
        }
    }

    fn signal(&self, path: &str) -> Option<DynSignal> {
        match path {
            "legend_items" => Some(DynSignal::from_signal(self.legend_items)),
            "tooltip_visible" => Some(DynSignal::from_signal(self.tooltip_visible)),
            "tooltip_opacity" => Some(DynSignal::from_signal(self.tooltip_opacity)),
            "tooltip_x" => Some(DynSignal::from_signal(self.tooltip_x)),
            "tooltip_y" => Some(DynSignal::from_signal(self.tooltip_y)),
            "tooltip_title" => Some(DynSignal::from_signal(self.tooltip_title)),
            "tooltip_items" => Some(DynSignal::from_signal(self.tooltip_items)),
            "docked_summary" => Some(DynSignal::from_signal(self.docked_summary)),
            "viewport_status" => Some(DynSignal::from_signal(self.viewport_status)),
            _ => None,
        }
    }

    fn call(&self, name: &str, args: &[Value]) -> Result<Value, CallError> {
        match name {
            "toggle_series" => {
                if let Some(id) = args
                    .first()
                    .and_then(Value::as_i64)
                    .and_then(|v| u32::try_from(v).ok())
                {
                    self.toggle_series(id);
                }
                Ok(Value::Unit)
            }
            "reset_zoom" => {
                self.reset_zoom();
                Ok(Value::Unit)
            }
            "zoom_center" => {
                let factor = args.first().and_then(Value::as_f64).unwrap_or(1.0);
                self.zoom_center(factor);
                Ok(Value::Unit)
            }
            _ => Err(CallError::UnknownMethod(name.to_string())),
        }
    }
}

impl IntoRegistryValue for ChartController {
    fn into_registry_value(self) -> Value {
        Value::Record(Rc::new(self))
    }
}

impl RegistryFieldExt for ChartController {
    fn registry_field_get(&self) -> Option<Value> {
        Some(self.clone().into_registry_value())
    }
}

impl Registry for PivotChartController {
    fn get(&self, path: &str) -> Option<Value> {
        if let Some(rest) = path.strip_prefix("chart.") {
            return self.chart.get(rest);
        }
        match path {
            "chart" => Some(self.chart.clone().into_registry_value()),
            "row_dim_label" => Some(Value::Str(self.row_dim_label.get())),
            "col_dim_label" => Some(Value::Str(self.col_dim_label.get())),
            "agg_label" => Some(Value::Str(self.agg_label.get())),
            "view_label" => Some(Value::Str(self.view_label.get())),
            "normalize_label" => Some(Value::Str(self.normalize_label.get())),
            "drill_label" => Some(Value::Str(self.drill_label.get())),
            "summary_label" => Some(Value::Str(self.summary_label.get())),
            "axis_flipped" => Some(Value::Bool(self.axis_flipped.get())),
            _ => None,
        }
    }

    fn signal(&self, path: &str) -> Option<DynSignal> {
        if let Some(rest) = path.strip_prefix("chart.") {
            return self.chart.signal(rest);
        }
        match path {
            "row_dim_label" => Some(DynSignal::from_signal(self.row_dim_label)),
            "col_dim_label" => Some(DynSignal::from_signal(self.col_dim_label)),
            "agg_label" => Some(DynSignal::from_signal(self.agg_label)),
            "view_label" => Some(DynSignal::from_signal(self.view_label)),
            "normalize_label" => Some(DynSignal::from_signal(self.normalize_label)),
            "drill_label" => Some(DynSignal::from_signal(self.drill_label)),
            "summary_label" => Some(DynSignal::from_signal(self.summary_label)),
            "axis_flipped" => Some(DynSignal::from_signal(self.axis_flipped)),
            _ => None,
        }
    }

    fn call(&self, name: &str, args: &[Value]) -> Result<Value, CallError> {
        if let Some(rest) = name.strip_prefix("chart.") {
            return self.chart.call(rest, args);
        }
        match name {
            "transpose" => {
                self.transpose();
                Ok(Value::Unit)
            }
            "drill_down" => {
                self.drill_down();
                Ok(Value::Unit)
            }
            "roll_up" => {
                self.roll_up();
                Ok(Value::Unit)
            }
            "toggle_axis_flip" => {
                self.toggle_axis_flip();
                Ok(Value::Unit)
            }
            _ => Err(CallError::UnknownMethod(name.to_string())),
        }
    }
}

impl IntoRegistryValue for PivotChartController {
    fn into_registry_value(self) -> Value {
        Value::Record(Rc::new(self))
    }
}

impl RegistryFieldExt for PivotChartController {
    fn registry_field_get(&self) -> Option<Value> {
        Some(self.clone().into_registry_value())
    }
}

impl Registry for Chart3dController {
    fn get(&self, path: &str) -> Option<Value> {
        match path {
            "data_draw" => Some(Value::CanvasDraw(self.data_draw.clone())),
            "overlay_draw" => Some(Value::CanvasDraw(self.overlay_draw.clone())),
            "on_pointer_down" => Some(Value::PointerHandler(self.on_pointer_down.clone())),
            "on_pointer_move" => Some(Value::PointerHandler(self.on_pointer_move.clone())),
            "on_pointer_up" => Some(Value::PointerHandler(self.on_pointer_up.clone())),
            "on_wheel" => Some(Value::WheelHandler(self.on_wheel.clone())),
            "on_pinch" => Some(Value::PinchHandler(self.on_pinch.clone())),
            "auto_orbit" => Some(Value::Bool(self.auto_orbit.get())),
            "live_wave" => Some(Value::Bool(self.live_wave.get())),
            "tooltip_visible" => Some(Value::Bool(self.tooltip_visible.get())),
            "tooltip_opacity" => Some(Value::Float(self.tooltip_opacity.get() as f64)),
            "tooltip_x" => Some(Value::Float(self.tooltip_x.get() as f64)),
            "tooltip_y" => Some(Value::Float(self.tooltip_y.get() as f64)),
            "tooltip_title" => Some(Value::Str(self.tooltip_title.get())),
            "tooltip_items" => Some(self.tooltip_items.get().into_registry_value()),
            "docked_summary" => Some(Value::Str(self.docked_summary.get())),
            "camera_status" => Some(Value::Str(self.camera_status.get())),
            _ => None,
        }
    }

    fn signal(&self, path: &str) -> Option<DynSignal> {
        match path {
            "auto_orbit" => Some(DynSignal::from_signal(self.auto_orbit)),
            "live_wave" => Some(DynSignal::from_signal(self.live_wave)),
            "tooltip_visible" => Some(DynSignal::from_signal(self.tooltip_visible)),
            "tooltip_opacity" => Some(DynSignal::from_signal(self.tooltip_opacity)),
            "tooltip_x" => Some(DynSignal::from_signal(self.tooltip_x)),
            "tooltip_y" => Some(DynSignal::from_signal(self.tooltip_y)),
            "tooltip_title" => Some(DynSignal::from_signal(self.tooltip_title)),
            "tooltip_items" => Some(DynSignal::from_signal(self.tooltip_items)),
            "docked_summary" => Some(DynSignal::from_signal(self.docked_summary)),
            "camera_status" => Some(DynSignal::from_signal(self.camera_status)),
            _ => None,
        }
    }

    fn call(&self, name: &str, _args: &[Value]) -> Result<Value, CallError> {
        match name {
            "toggle_wireframe" => {
                self.toggle_wireframe();
                Ok(Value::Unit)
            }
            "toggle_contours" => {
                self.toggle_contours();
                Ok(Value::Unit)
            }
            "toggle_floor_projection" => {
                self.toggle_floor_projection();
                Ok(Value::Unit)
            }
            "toggle_auto_orbit" => {
                self.toggle_auto_orbit();
                Ok(Value::Unit)
            }
            "toggle_live_wave" => {
                self.toggle_live_wave();
                Ok(Value::Unit)
            }
            _ => Err(CallError::UnknownMethod(name.to_string())),
        }
    }
}

impl IntoRegistryValue for Chart3dController {
    fn into_registry_value(self) -> Value {
        Value::Record(Rc::new(self))
    }
}

impl RegistryFieldExt for Chart3dController {
    fn registry_field_get(&self) -> Option<Value> {
        Some(self.clone().into_registry_value())
    }
}
