use adw::prelude::*;
use barkeep_core::card::Group;

/// Icon ids, as saved in cards.json and exports, with their labels. Each
/// has a barkeep-group-<id>-symbolic.svg in resources/group-icons.
/// Removing or renaming an id drops the icon from groups that use it.
const GROUP_ICONS: &[(&str, &str)] = &[
    ("shopping-cart", "Shopping cart"),
    ("hanger", "Clothes hanger"),
    ("bread", "Bread"),
    ("meat", "Meat"),
    ("fish", "Fish"),
    ("cake", "Cake"),
    ("ice-cream", "Ice cream"),
    ("coffee", "Coffee"),
    ("restaurant", "Fork and knife"),
    ("fast-food", "Fast food"),
    ("noodles", "Noodles"),
    ("cocktail", "Cocktail"),
    ("wine", "Wine"),
    ("beer", "Beer"),
    ("pill", "Pill"),
    ("stethoscope", "Stethoscope"),
    ("tooth", "Tooth"),
    ("heart", "Heart"),
    ("dumbbell", "Dumbbell"),
    ("running", "Running"),
    ("bicycle", "Cycling"),
    ("football", "Football"),
    ("tennis", "Tennis"),
    ("golf", "Golf"),
    ("theater", "Theater masks"),
    ("ticket", "Ticket"),
    ("music-note", "Music"),
    ("gamepad", "Game controller"),
    ("die", "Die"),
    ("puzzle-piece", "Puzzle piece"),
    ("library", "Library"),
    ("open-book", "Open book"),
    ("museum", "Museum"),
    ("graduation-cap", "Graduation cap"),
    ("paintbrush", "Paintbrush"),
    ("photo-camera", "Camera"),
    ("dog", "Dog"),
    ("cat", "Cat"),
    ("horse", "Horse"),
    ("leaf", "Leaf"),
    ("fuel", "Fuel pump"),
    ("car", "Car"),
    ("electric-car", "Electric car"),
    ("bus", "Bus"),
    ("train", "Train"),
    ("airplane", "Airplane"),
    ("ferry", "Ferry"),
    ("bed", "Bed"),
    ("parking", "Parking"),
    ("map", "Map"),
    ("mountain", "Mountains"),
    ("scissors", "Scissors"),
    ("barber", "Comb and scissors"),
    ("wrench", "Wrench"),
    ("building", "Building"),
    ("bank", "Bank"),
    ("coin", "Coin"),
    ("credit-card", "Credit card"),
    ("briefcase", "Briefcase"),
    ("phone", "Phone"),
    ("laptop", "Laptop"),
    ("newspaper", "Newspaper"),
    ("christmas", "Christmas tree"),
    ("rings", "Wedding rings"),
    ("people", "People"),
    ("globe", "Globe"),
];

/// For the "All" tab.
pub const ALL_ICON: &str = "barkeep-group-all-symbolic";
const NO_ICON: &str = "barkeep-group-none-symbolic";

fn resource_name(id: &str) -> String {
    format!("barkeep-group-{id}-symbolic")
}

/// None if the group has no icon, or has one this version doesn't know.
pub fn icon_name(group: &Group) -> Option<String> {
    let id = group.icon.as_deref()?;
    GROUP_ICONS.iter().any(|(known, _)| *known == id).then(|| resource_name(id))
}

/// A button showing the group's icon, which opens a grid of all of them.
/// `on_chosen` gets the new icon id, or None for no icon.
pub fn build_picker(group: &Group, on_chosen: impl Fn(Option<String>) + Clone + 'static) -> gtk::MenuButton {
    let current = icon_name(group);
    let button = gtk::MenuButton::builder()
        .icon_name(current.as_deref().unwrap_or(NO_ICON))
        .tooltip_text("Choose icon")
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    if current.is_none() {
        button.add_css_class("dim-label");
    }

    // Built on first open: one grid per group is too many widgets to
    // build along with the list.
    button.set_create_popup_func(move |button| {
        let grid = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .homogeneous(true)
            .min_children_per_line(5)
            .max_children_per_line(5)
            .build();
        let none = (NO_ICON.to_string(), "No icon", None);
        let icons = GROUP_ICONS
            .iter()
            .map(|(id, label)| (resource_name(id), *label, Some(id.to_string())));
        for (name, label, id) in std::iter::once(none).chain(icons) {
            let choice = gtk::Button::builder()
                .icon_name(&name)
                .tooltip_text(label)
                .css_classes(["flat", "group-icon-choice"])
                .build();
            if id.is_none() {
                choice.add_css_class("dim-label");
            }
            if current.as_deref().unwrap_or(NO_ICON) == name {
                choice.add_css_class("current");
            }
            let on_chosen = on_chosen.clone();
            let menu_button = button.downgrade();
            choice.connect_clicked(move |_| {
                if let Some(menu_button) = menu_button.upgrade() {
                    menu_button.popdown();
                }
                on_chosen(id.clone());
            });
            grid.insert(&choice, -1);
        }
        let scroller = gtk::ScrolledWindow::builder()
            .child(&grid)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_width(true)
            .propagate_natural_height(true)
            .max_content_height(300)
            .build();
        button.set_popover(Some(&gtk::Popover::builder().child(&scroller).build()));
    });
    button
}
