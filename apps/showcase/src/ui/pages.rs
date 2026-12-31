#[cfg(feature = "charts")]
mod chart_datasets;
#[cfg(feature = "charts")]
pub mod charts_page;
#[cfg(not(feature = "charts"))]
pub mod charts_page_stub;
#[cfg(not(feature = "charts"))]
pub use charts_page_stub as charts_page;
pub mod common_page;
pub mod liquid_glass_page;
pub mod main_page;
pub mod material3_page;
pub mod tailwind_page;
#[cfg(feature = "charts")]
pub mod viewer3d_page;
#[cfg(not(feature = "charts"))]
pub mod viewer3d_page_stub;
#[cfg(not(feature = "charts"))]
pub use viewer3d_page_stub as viewer3d_page;
