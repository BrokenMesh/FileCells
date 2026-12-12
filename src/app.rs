use crate::scan::{self, NodeId, ScanHandle, Tree, NO_NODE};
use crate::treemap::TreemapView;
use crate::treeview::TreeView;
use crate::util::{self, fmt_count, fmt_pct, fmt_size};
use eframe::egui::{self, Color32, Key, Layout, RichText};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
#[cfg(windows)]
use std::sync::Mutex;

pub enum Action {
    Select(NodeId),
    /// Select and expand/scroll the tree view to it.
    SelectReveal(NodeId),
    ToggleExpand(NodeId),
    ZoomTo(NodeId),
    ZoomOut,
    ResetZoom,
    ShowInExplorer(NodeId),
    Open(NodeId),
    CopyPath(NodeId),
}

pub struct FileCellsApp {
    path_input: String,
    scan: Option<ScanHandle>,
    tree: Option<Arc<Tree>>,
    selected: NodeId,
    treeview: TreeView,
    treemap: TreemapView,
    roots: Vec<String>,
    message: Option<String>,
    tree_open: bool,
    #[cfg(windows)]
    install_state: crate::install::State,
    #[cfg(windows)]
    install_job: Option<Arc<Mutex<Option<crate::install::Outcome>>>>,
}

impl FileCellsApp {
    pub fn new(cc: &eframe::CreationContext<'_>, initial: Option<PathBuf>) -> Self {
        crate::setup_style(&cc.egui_ctx);
        let mut app = Self {
            path_input: String::new(),
            scan: None,
            tree: None,
            selected: NO_NODE,
            treeview: TreeView::default(),
            treemap: TreemapView::default(),
            roots: util::quick_roots(),
            message: None,
            tree_open: true,
            #[cfg(windows)]
            install_state: crate::install::state(),
            #[cfg(windows)]
            install_job: None,
        };
        if let Some(p) = initial {
            app.path_input = p.to_string_lossy().into_owned();
            app.start_scan(&cc.egui_ctx);
        }
        app
    }

    fn start_scan(&mut self, ctx: &egui::Context) {
        let path = util::normalize_input_path(&self.path_input);
        if self.path_input.trim().is_empty() {
            self.message = Some("Enter or browse to a folder first.".into());
            return;
        }
        if !path.is_dir() {
            self.message = Some(format!("Not a folder: {}", path.display()));
            return;
        }
        let path = std::path::absolute(&path).unwrap_or(path);
        if let Some(s) = &self.scan {
            s.cancel();
        }
        self.message = None;
        let ctx = ctx.clone();
        self.scan = Some(scan::start_scan(path, move || ctx.request_repaint()));
    }

    fn apply(&mut self, ctx: &egui::Context, actions: Vec<Action>) {
        let Some(tree) = self.tree.clone() else { return };
        if actions.is_empty() {
            return;
        }
        // Actions may start an animation or change the selection: draw again.
        ctx.request_repaint();
        let now = ctx.input(|i| i.time);
        for a in actions {
            match a {
                Action::Select(id) => self.selected = id,
                Action::SelectReveal(id) => {
                    self.selected = id;
                    self.treeview.reveal(&tree, id);
                }
                Action::ToggleExpand(id) => self.treeview.toggle(id),
                Action::ZoomTo(id) => self.treemap.zoom_to(&tree, id, now),
                Action::ZoomOut => self.treemap.zoom_out(&tree, now),
                Action::ResetZoom => self.treemap.reset_zoom(now),
                Action::ShowInExplorer(id) => util::show_in_explorer(&tree.path(id)),
                Action::Open(id) => util::open_path(&tree.path(id)),
                Action::CopyPath(id) => ctx.copy_text(tree.path(id).to_string_lossy().into_owned()),
            }
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("FileCells").strong().color(Color32::from_rgb(120, 180, 255)));
            ui.separator();
            ui.toggle_value(&mut self.tree_open, "Tree view").on_hover_text("Show or hide the tree view");
            ui.separator();
            let scanning = self.scan.is_some();
            let edit = egui::TextEdit::singleline(&mut self.path_input)
                .hint_text("Folder to scan, e.g. C:\\Users")
                .desired_width((ui.available_width() - 420.0).max(160.0));
            let resp = ui.add(edit);
            if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !scanning {
                self.start_scan(ui.ctx());
            }
            if cfg!(windows) && ui.button("Browse…").clicked() {
                if let Some(p) = util::pick_folder(&self.path_input) {
                    self.path_input = p.to_string_lossy().into_owned();
                    self.start_scan(ui.ctx());
                }
            }
            if scanning {
                if ui.button("Cancel").clicked() {
                    if let Some(s) = &self.scan {
                        s.cancel();
                    }
                }
            } else if ui.button(RichText::new("Scan").strong()).clicked() {
                self.start_scan(ui.ctx());
            }
            ui.separator();
            for r in self.roots.clone() {
                if ui.add_enabled(!scanning, egui::Button::new(&r).small()).on_hover_text(format!("Scan {r}")).clicked() {
                    self.path_input = r;
                    self.start_scan(ui.ctx());
                }
            }
            #[cfg(windows)]
            self.install_button(ui);
        });
    }

    #[cfg(windows)]
    fn install_button(&mut self, ui: &mut egui::Ui) {
        use crate::install::{Outcome, State};
        if self.install_state == State::RunningInstalled {
            return;
        }
        ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
            if self.install_job.is_some() {
                ui.add_enabled(false, egui::Button::new("Installing…"));
                return;
            }
            let (label, hover) = if self.install_state == State::OtherCopyInstalled {
                ("Update install", "Replace the installed copy in Program Files with this version")
            } else {
                ("Install", "Copy FileCells to Program Files and add a Start Menu shortcut")
            };
            if ui.button(label).on_hover_text(hover).clicked() {
                let slot: Arc<Mutex<Option<Outcome>>> = Arc::default();
                let (s, ctx) = (slot.clone(), ui.ctx().clone());
                if crate::install::start_install(move |o| {
                    *s.lock().unwrap() = Some(o);
                    ctx.request_repaint();
                }) {
                    self.install_job = Some(slot);
                }
            }
        });
    }

    #[cfg(windows)]
    fn poll_install(&mut self) {
        use crate::install::Outcome;
        let Some(job) = &self.install_job else { return };
        let Some(outcome) = job.lock().unwrap().take() else { return };
        self.install_job = None;
        self.install_state = crate::install::state();
        self.message = Some(match outcome {
            Outcome::Finished { ok: true } => "FileCells was installed. Start it from the Start Menu.".into(),
            Outcome::Finished { ok: false } => "Installation failed.".into(),
            Outcome::Cancelled => "Installation cancelled.".into(),
            Outcome::Failed(e) => format!("Installation failed: {e}"),
        });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        if let Some(s) = &self.scan {
            let p = &s.progress;
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!(
                    "Scanning…  {} files   {} folders   {}   {:.1} s",
                    fmt_count(p.files.load(Ordering::Relaxed)),
                    fmt_count(p.dirs.load(Ordering::Relaxed)),
                    fmt_size(p.bytes.load(Ordering::Relaxed)),
                    s.started.elapsed().as_secs_f32()
                ));
                let cur = p.current.lock().map(|c| c.clone()).unwrap_or_default();
                ui.add(egui::Label::new(RichText::new(cur).weak()).truncate());
            });
            return;
        }
        let Some(tree) = self.tree.clone() else {
            ui.horizontal(|ui| {
                ui.label(self.message.as_deref().unwrap_or("Pick a folder or drive and press Scan."));
            });
            return;
        };

        ui.horizontal(|ui| {
            if self.selected != NO_NODE {
                let id = self.selected;
                let n = tree.node(id);
                if ui.button("Show in Explorer").clicked() {
                    actions.push(Action::ShowInExplorer(id));
                }
                if ui.button(if n.is_dir { "Open folder" } else { "Open file" }).clicked() {
                    actions.push(Action::Open(id));
                }
                if ui.button("Copy path").clicked() {
                    actions.push(Action::CopyPath(id));
                }
                ui.separator();
                ui.label(RichText::new(fmt_size(n.size)).strong());
                ui.label(format!(
                    "{} of parent · {} of total",
                    fmt_pct(tree.fraction_of_parent(id)),
                    fmt_pct(tree.fraction_of_root(id))
                ));
                if n.is_dir {
                    ui.label(format!("· {} files · {} folders", fmt_count(n.files), fmt_count(n.dirs)));
                }
                ui.separator();
                let path = tree.path(id).to_string_lossy().into_owned();
                ui.add(egui::Label::new(RichText::new(path).monospace()).truncate());
            }
        });
        ui.horizontal(|ui| {
            let root = tree.node(Tree::ROOT);
            let mut s = format!(
                "{}: {} in {} files, {} folders · scanned in {:.2} s",
                tree.root_path.display(),
                fmt_size(root.size),
                fmt_count(root.files),
                fmt_count(root.dirs),
                tree.elapsed.as_secs_f32()
            );
            if tree.errors > 0 {
                s.push_str(&format!(" · {} unreadable", fmt_count(tree.errors)));
            }
            if tree.cancelled {
                s.push_str(" · CANCELLED (partial result)");
            }
            ui.label(RichText::new(s).weak());
            if let Some(m) = &self.message {
                ui.label(RichText::new(m).color(Color32::from_rgb(240, 140, 100)));
            }
        });
    }

    fn keyboard(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let Some(tree) = self.tree.clone() else { return };
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        if let Some(n) = self.treeview.key_nav(ctx, &tree, self.selected) {
            self.selected = n;
        }
        let (enter, back, esc) =
            ctx.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Backspace), i.key_pressed(Key::Escape)));
        if enter && self.selected != NO_NODE {
            actions.push(Action::ZoomTo(self.selected));
        }
        if back {
            actions.push(Action::ZoomOut);
        }
        if esc {
            actions.push(Action::ResetZoom);
        }
    }
}

impl eframe::App for FileCellsApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        // Poll the scanner.
        if let Some(s) = &self.scan {
            if let Some(tree) = s.try_take() {
                let tree = Arc::new(tree);
                self.treeview.reset(&tree);
                self.treemap.reset();
                self.selected = Tree::ROOT;
                self.tree = Some(tree);
                self.scan = None;
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }

        #[cfg(windows)]
        self.poll_install();

        let mut actions = Vec::new();
        self.keyboard(&ctx, &mut actions);

        egui::Panel::top("toolbar").show(ui, |ui| {
            ui.add_space(4.0);
            self.toolbar(ui);
            ui.add_space(2.0);
        });
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.add_space(3.0);
            self.status_bar(ui, &mut actions);
            ui.add_space(1.0);
        });

        let Some(tree) = self.tree.clone() else {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.with_layout(Layout::centered_and_justified(egui::Direction::TopDown), |ui| {
                    if self.scan.is_some() {
                        ui.label(RichText::new("Scanning…").size(20.0));
                    } else {
                        ui.label(
                            RichText::new(
                                "Choose a folder (type a path, Browse…, or click a drive) and press Scan.\n\n\
                                 Cell view: mouse wheel = zoom, drag = pan, double-click = zoom into folder,\n\
                                 right-click = menu (Show in Explorer, Open, Copy path).\n\
                                 Keys: arrows = navigate tree, Enter = zoom to selection, Backspace = zoom out, Esc = reset.",
                            )
                            .size(15.0)
                            .weak(),
                        );
                    }
                });
            });
            return;
        };

        egui::Panel::left("tree")
            .resizable(true)
            .default_size(560.0)
            .size_range(200.0..=1400.0)
            .show_collapsible(ui, &mut self.tree_open, |ui| {
                self.treeview.show(ui, &tree, self.selected, &mut actions);
            });
        egui::CentralPanel::default().show(ui, |ui| {
            self.treemap.show(ui, &tree, self.selected, &mut actions);
        });

        self.apply(&ctx, actions);
    }
}

/// Context menu shared by the tree view and the cell view.
pub fn node_menu(ui: &mut egui::Ui, tree: &Tree, id: NodeId, actions: &mut Vec<Action>) {
    let n = tree.node(id);
    let name = if id == Tree::ROOT { tree.root_path.to_string_lossy().into_owned() } else { tree.name(id).to_owned() };
    ui.label(RichText::new(format!("{name}  ({})", fmt_size(n.size))).strong());
    ui.separator();
    if ui.button("Show in Explorer").clicked() {
        actions.push(Action::ShowInExplorer(id));
        ui.close();
    }
    if ui.button(if n.is_dir { "Open folder" } else { "Open file" }).clicked() {
        actions.push(Action::Open(id));
        ui.close();
    }
    if ui.button("Copy path").clicked() {
        actions.push(Action::CopyPath(id));
        ui.close();
    }
    ui.separator();
    if n.is_dir {
        if ui.button("Zoom cell view here").clicked() {
            actions.push(Action::ZoomTo(id));
            ui.close();
        }
    } else if n.parent != NO_NODE && ui.button("Zoom cell view to folder").clicked() {
        actions.push(Action::ZoomTo(n.parent));
        ui.close();
    }
    if ui.button("Select in tree").clicked() {
        actions.push(Action::SelectReveal(id));
        ui.close();
    }
}
