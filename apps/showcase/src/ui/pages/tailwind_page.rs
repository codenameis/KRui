use krui::controls::tailwind::{
    CommandEntry, TableRow, TwActivityFeed, TwAvatarStack, TwBreadcrumbs, TwCommandPalette,
    TwDataTable, TwEmptyState, TwPagination, TwStatCard, TwWizardSteps,
};
use krui::controls::themes::TailwindTheme;
use ui::{StylesheetSlot, View};

#[derive(Clone, Debug)]
struct TailwindState {
    palette_query: String,
    last_command: String,
    visible_commands: Vec<CommandEntry>,
    crumb_depth: u8,
    page: u8,
    page_summary: String,
    wizard_step: u8,
    rows: Vec<TableRow>,
    latest_event: String,
}

impl Default for TailwindState {
    fn default() -> Self {
        Self {
            palette_query: String::new(),
            last_command: "Press ⌘K or click trigger".to_string(),
            visible_commands: all_commands(),
            crumb_depth: 3,
            page: 1,
            page_summary: format_page_summary(1),
            wizard_step: 1,
            rows: default_rows(),
            latest_event: "Workspace mounted on Tailwind CSS v4".to_string(),
        }
    }
}

#[derive(View)]
pub struct TailwindPage {
    theme_sheet: StylesheetSlot<TailwindTheme>,
    state: TailwindState,
    palette_open: bool,
    sort_desc: bool,
}

impl TailwindPage {
    fn on_toggle_palette(&mut self) {
        self.palette_open = !self.palette_open;
    }

    fn on_palette_query(&mut self, next: String) {
        let needle = next.trim().to_ascii_lowercase();
        self.state.visible_commands = if needle.is_empty() {
            all_commands()
        } else {
            all_commands()
                .into_iter()
                .filter(|c| c.label.to_ascii_lowercase().contains(&needle))
                .collect()
        };
        self.state.palette_query = next;
    }

    fn on_run_command(&mut self, cmd: String) {
        self.state.last_command = format!("Executed: {cmd}");
        self.state.latest_event = format!("Command Palette -> {cmd}");
        self.palette_open = false;
    }

    fn on_crumb(&mut self, depth: u8) {
        self.state.crumb_depth = depth;
        self.state.latest_event = format!("Breadcrumb navigated to level {depth}");
    }

    fn on_page(&mut self, next: u8) {
        self.state.page = next;
        self.state.page_summary = format_page_summary(next);
        self.state.latest_event = format!("Pagination moved to page {next}");
    }

    fn on_step(&mut self, next: u8) {
        self.state.wizard_step = next;
        self.state.latest_event = format!("Wizard step set to #{}", next + 1);
    }

    fn on_sort_toggle(&mut self) {
        self.sort_desc = !self.sort_desc;
        self.state.rows.reverse();
        self.state.latest_event = if self.sort_desc {
            "Data table sorted descending".to_string()
        } else {
            "Data table sorted ascending".to_string()
        };
    }

    fn on_row_action(&mut self, row_id: u64) {
        let name = self
            .state
            .rows
            .iter()
            .find(|r| r.id == row_id)
            .map_or("unknown", |r| r.name.as_str());
        self.state.latest_event = format!("Inspecting service: {name}");
    }

    fn on_empty_primary(&mut self) {
        self.state.rows = default_rows();
        self.state.latest_event = "Sample records refreshed".to_string();
    }

    fn on_empty_secondary(&mut self) {
        self.state.latest_event = "Tailwind v4 token guide opened".to_string();
    }
}

fn format_page_summary(page: u8) -> String {
    let start = (u32::from(page.max(1)) - 1) * 10 + 1;
    let end = start + 9;
    format!("Showing {start}–{end} of 40 items")
}

fn all_commands() -> Vec<CommandEntry> {
    vec![
        CommandEntry {
            id: 1,
            label: "Deploy Release Bundle".into(),
            shortcut: "D",
        },
        CommandEntry {
            id: 2,
            label: "Inspect Theme Tokens".into(),
            shortcut: "T",
        },
        CommandEntry {
            id: 3,
            label: "Run Headless Frame Check".into(),
            shortcut: "B",
        },
        CommandEntry {
            id: 4,
            label: "Open Architecture ADR".into(),
            shortcut: "A",
        },
    ]
}

fn default_rows() -> Vec<TableRow> {
    vec![
        TableRow {
            id: 1,
            name: "krui-css-engine".into(),
            role: "Engine".into(),
            status: "Healthy".into(),
            latency: "1.2 ms".into(),
        },
        TableRow {
            id: 2,
            name: "krui-renderer".into(),
            role: "GPU".into(),
            status: "Healthy".into(),
            latency: "2.4 ms".into(),
        },
        TableRow {
            id: 3,
            name: "krui-controls".into(),
            role: "Widgets".into(),
            status: "Ready".into(),
            latency: "0.3 ms".into(),
        },
        TableRow {
            id: 4,
            name: "krui-web".into(),
            role: "WASM".into(),
            status: "Preview".into(),
            latency: "0.8 ms".into(),
        },
    ]
}
