use krui::controls::tailwind::{
    CommandEntry, TableRow, TwActivityFeed, TwAvatarStack, TwBreadcrumbs, TwCommandPalette,
    TwDataTable, TwEmptyState, TwPagination, TwStatCard, TwWizardSteps,
};
use krui::controls::themes::TailwindTheme;
use ui::{StylesheetSlot, View};

#[derive(View)]
#[ui(on_init = "init")]
pub struct TailwindPage {
    theme_sheet: StylesheetSlot<TailwindTheme>,
    palette_query: String,
    #[ui(default = "Press ⌘K or click trigger")]
    last_command: String,
    visible_commands: Vec<CommandEntry>,
    #[ui(default = 3)]
    crumb_depth: u8,
    #[ui(default = 1)]
    page: u8,
    page_summary: String,
    #[ui(default = 1)]
    wizard_step: u8,
    rows: Vec<TableRow>,
    #[ui(default = "Workspace mounted on Tailwind CSS v4")]
    latest_event: String,
    palette_open: bool,
    sort_desc: bool,
}

impl TailwindPage {
    fn init(&mut self) {
        self.visible_commands = all_commands();
        self.page_summary = format_page_summary(self.page);
        self.rows = default_rows();
    }

    fn on_toggle_palette(&mut self) {
        self.palette_open = !self.palette_open;
    }

    fn on_palette_query(&mut self, next: String) {
        let needle = next.trim().to_ascii_lowercase();
        self.visible_commands = if needle.is_empty() {
            all_commands()
        } else {
            all_commands()
                .into_iter()
                .filter(|c| c.label.to_ascii_lowercase().contains(&needle))
                .collect()
        };
        self.palette_query = next;
    }

    fn on_run_command(&mut self, cmd: String) {
        self.last_command = format!("Executed: {cmd}");
        self.latest_event = format!("Command Palette -> {cmd}");
        self.palette_open = false;
    }

    fn on_crumb(&mut self, depth: u8) {
        self.crumb_depth = depth;
        self.latest_event = format!("Breadcrumb navigated to level {depth}");
    }

    fn on_page(&mut self, next: u8) {
        self.page = next;
        self.page_summary = format_page_summary(next);
        self.latest_event = format!("Pagination moved to page {next}");
    }

    fn on_step(&mut self, next: u8) {
        self.wizard_step = next;
        self.latest_event = format!("Wizard step set to #{}", next + 1);
    }

    fn on_sort_toggle(&mut self) {
        self.sort_desc = !self.sort_desc;
        self.rows.reverse();
        self.latest_event = if self.sort_desc {
            "Data table sorted descending".to_string()
        } else {
            "Data table sorted ascending".to_string()
        };
    }

    fn on_row_action(&mut self, row_id: u64) {
        let name = self
            .rows
            .iter()
            .find(|r| r.id == row_id)
            .map_or("unknown", |r| r.name.as_str());
        self.latest_event = format!("Inspecting service: {name}");
    }

    fn on_empty_primary(&mut self) {
        self.rows = default_rows();
        self.latest_event = "Sample records refreshed".to_string();
    }

    fn on_empty_secondary(&mut self) {
        self.latest_event = "Tailwind v4 token guide opened".to_string();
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
