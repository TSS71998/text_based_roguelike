use super::{
    Attribute, Attributes, Consumable, Equipped, Hidden, HungerClock, HungerState, InBackpack, Map,
    Name, Pools, RunState, State, Viewshed,
    gamelog::GameLog,
    render::{self, ViewMode, top_down},
    rex_assets::RexAssets,
};
use crate::engine::{Ctx, Key, Point, RGB};
use specs::prelude::*;

#[derive(PartialEq, Clone, Copy)]
pub enum ItemMenuResult {
    Cancel,
    NoResponse,
    Selected,
}

#[derive(PartialEq, Clone, Copy)]
pub enum MainMenuSelection {
    NewGame,
    LoadGame,
    Quit,
}

#[derive(PartialEq, Clone, Copy)]
pub enum MainMenuResult {
    NoSelection { selected: MainMenuSelection },
    Selected { selected: MainMenuSelection },
}

pub enum GameOverResult {
    NoSelection,
    QuitToMenu,
}

pub fn draw_ui(ecs: &World, ctx: &mut Ctx) {
    use crate::engine::to_cp437;
    let box_gray: RGB = RGB::from_hex("#999999").expect("Opps");
    let black = RGB::named(crate::engine::BLACK);
    let white = RGB::named(crate::engine::WHITE);

    if render::effective_view(ecs) == ViewMode::FirstPerson {
        draw_first_person_ui(ecs, ctx);
        return;
    }

    draw_hollow_box(ctx, 0, 0, 79, 59, box_gray, black);
    draw_hollow_box(ctx, 0, 0, 49, 45, box_gray, black);
    draw_hollow_box(ctx, 0, 45, 79, 14, box_gray, black);
    draw_hollow_box(ctx, 49, 0, 30, 8, box_gray, black);

    ctx.set(0, 45, box_gray, black, to_cp437('├'));
    ctx.set(49, 8, box_gray, black, to_cp437('├'));
    ctx.set(49, 0, box_gray, black, to_cp437('┬'));
    ctx.set(49, 45, box_gray, black, to_cp437('┴'));
    ctx.set(79, 8, box_gray, black, to_cp437('┤'));
    ctx.set(79, 45, box_gray, black, to_cp437('┤'));

    let map = ecs.fetch::<Map>();
    let name_length = map.name.len() + 2;
    let x_pos = (22 - (name_length / 2)) as i32;
    ctx.set(x_pos, 0, box_gray, black, to_cp437('┤'));
    ctx.set(
        x_pos + name_length as i32,
        0,
        box_gray,
        black,
        to_cp437('├'),
    );
    ctx.print_color(x_pos + 1, 0, white, black, &map.name);
    std::mem::drop(map);

    let player_entity = ecs.fetch::<Entity>();
    let pools = ecs.read_storage::<Pools>();
    let player_pools = pools.get(*player_entity).unwrap();
    let health = format!(
        "Health: {}/{}",
        player_pools.hit_points.current, player_pools.hit_points.max
    );
    let mana = format!(
        "Mana: {}/{}",
        player_pools.mana.current, player_pools.mana.max
    );
    let xp = format!("Level: {}", player_pools.level);
    let xp_level_start = (player_pools.level - 1) * 1000;
    ctx.print_color(50, 1, white, black, &health);
    ctx.print_color(50, 2, white, black, &mana);
    ctx.print_color(50, 3, white, black, &xp);
    ctx.draw_bar_horizontal(
        64,
        1,
        14,
        player_pools.hit_points.current,
        player_pools.hit_points.max,
        RGB::named(crate::engine::RED),
        RGB::named(crate::engine::BLACK),
    );
    ctx.draw_bar_horizontal(
        64,
        2,
        14,
        player_pools.mana.current,
        player_pools.mana.max,
        RGB::named(crate::engine::BLUE),
        RGB::named(crate::engine::BLACK),
    );
    ctx.draw_bar_horizontal(
        64,
        3,
        14,
        player_pools.xp - xp_level_start,
        1000,
        RGB::named(crate::engine::GOLD),
        RGB::named(crate::engine::BLACK),
    );

    let attributes = ecs.read_storage::<Attributes>();
    let attr = attributes.get(*player_entity).unwrap();
    draw_attribute("Might:", &attr.might, 4, ctx);
    draw_attribute("Quickness:", &attr.quickness, 5, ctx);
    draw_attribute("Fitness:", &attr.fitness, 6, ctx);
    draw_attribute("Intelligence:", &attr.intelligence, 7, ctx);

    let mut y = 9;
    let equipped = ecs.read_storage::<Equipped>();
    let name = ecs.read_storage::<Name>();
    for (equipped_by, item_name) in (&equipped, &name).join() {
        if equipped_by.owner == *player_entity {
            ctx.print_color(50, y, white, black, &item_name.name);
            y += 1;
        }
    }

    y += 1;
    let green = RGB::from_f32(0.0, 1.0, 0.0);
    let yellow = RGB::named(crate::engine::YELLOW);
    let consumables = ecs.read_storage::<Consumable>();
    let backpack = ecs.read_storage::<InBackpack>();
    let mut index = 1;
    for (carried_by, _consumable, item_name) in (&backpack, &consumables, &name).join() {
        if carried_by.owner == *player_entity && index < 10 {
            ctx.print_color(50, y, yellow, black, &format!("↑{}", index));
            ctx.print_color(53, y, green, black, &item_name.name);
            y += 1;
            index += 1;
        }
    }

    let hunger = ecs.read_storage::<HungerClock>();
    let hc = hunger.get(*player_entity).unwrap();
    match hc.state {
        HungerState::WellFed => ctx.print_color(
            50,
            44,
            RGB::named(crate::engine::GREEN),
            RGB::named(crate::engine::BLACK),
            "Well Fed",
        ),
        HungerState::Normal => {}
        HungerState::Hungry => ctx.print_color(
            50,
            44,
            RGB::named(crate::engine::ORANGE),
            RGB::named(crate::engine::BLACK),
            "Hungry",
        ),
        HungerState::Starving => ctx.print_color(
            50,
            44,
            RGB::named(crate::engine::RED),
            RGB::named(crate::engine::BLACK),
            "Starving",
        ),
    }

    let log = ecs.fetch::<GameLog>();
    let mut y = 46;
    for s in log.entries.iter().rev().take(13) {
        if y < 59 {
            ctx.print(2, y, s);
        }
        y += 1;
    }

    if render::effective_view(ecs) == ViewMode::TopDown {
        draw_tooltips(ecs, ctx);
    }
}

fn draw_first_person_ui(ecs: &World, ctx: &mut Ctx) {
    use crate::engine::to_cp437;
    let box_gray: RGB = RGB::from_hex("#999999").expect("Opps");
    let black = RGB::named(crate::engine::BLACK);
    let white = RGB::named(crate::engine::WHITE);
    let (_, _, view_w, view_h) = render::FP_VIEWPORT;
    let panel_y = view_h + 1;
    const SPLIT_X: i32 = 51;
    const STATS_X: i32 = SPLIT_X + 2;
 
    draw_hollow_box(ctx, 0, 0, 79, 59, box_gray, black);
    draw_hollow_box(ctx, 0, panel_y, 79, 59 - panel_y, box_gray, black);
    ctx.set(0, panel_y, box_gray, black, to_cp437('├'));
    ctx.set(79, panel_y, box_gray, black, to_cp437('┤'));
    for y in panel_y + 1..59 {
        ctx.set(SPLIT_X, y, box_gray, black, to_cp437('│'));
    }
    ctx.set(SPLIT_X, panel_y, box_gray, black, to_cp437('┬'));
    ctx.set(SPLIT_X, 59, box_gray, black, to_cp437('┴'));

    {
        let map = ecs.fetch::<Map>();
        let len = map.name.chars().count() as i32 + 2;
        let x = 1 + (view_w - len) / 2;
        ctx.set(x, 0, box_gray, black, to_cp437('┤'));
        ctx.set(x + len, 0, box_gray, black, to_cp437('├'));
        ctx.print_color(x + 1, 0, white, black, &map.name);
    }

    let log_w = (SPLIT_X - 3) as usize;
    let rows = (59 - panel_y - 1) as usize;
    let log = ecs.fetch::<GameLog>();
    let lines: Vec<String> = log.entries.iter().rev().flat_map(|s| wrap(s, log_w)).take(rows).collect();
    for (i, line) in lines.iter().enumerate() {
        ctx.print(2, panel_y + 1 + i as i32, line);
    }

    let player_entity = ecs.fetch::<Entity>();
    let pools = ecs.read_storage::<Pools>();
    let p = pools.get(*player_entity).unwrap();
    let bar_x = STATS_X + 12;
    let bar_w = 78 - bar_x;
    let mut y = panel_y + 1;
    let xp_level_start = (p.level - 1) * 1000;
    for (label, current, max, colour) in [
        (format!("HP {}/{}", p.hit_points.current, p.hit_points.max), p.hit_points.current, p.hit_points.max, crate::engine::RED),
        (format!("MP {}/{}", p.mana.current, p.mana.max), p.mana.current, p.mana.max, crate::engine::BLUE),
        (format!("Level {}", p.level), p.xp - xp_level_start, 1000, crate::engine::GOLD),
    ] {
        ctx.print_color(STATS_X, y, white, black, &label);
        ctx.draw_bar_horizontal(bar_x, y, bar_w, current, max, RGB::named(colour), black);
        y += 1;
    }
 
    let attributes = ecs.read_storage::<Attributes>();
    let attr = attributes.get(*player_entity).unwrap();
    for (row, pair) in [[("Mig", &attr.might), ("Qui", &attr.quickness)], [("Fit", &attr.fitness), ("Int", &attr.intelligence)]].iter().enumerate() {
        for (col, (name, a)) in pair.iter().enumerate() {
            let x = STATS_X + col as i32 * 12;
            ctx.print_color(x, y + row as i32, RGB::from_hex("#CCCCCC").expect("Opps"), black, name);
            ctx.print_color(x + 4, y + row as i32, attribute_color(a), black, format!("{:>2} {:+}", a.base + a.modifiers, a.bonus));
        }
    }
    y += 2;
 
    let hunger = ecs.read_storage::<HungerClock>();
    let (text, colour) = match hunger.get(*player_entity).map(|h| h.state) {
        Some(HungerState::WellFed) => ("Well Fed", crate::engine::GREEN),
        Some(HungerState::Hungry) => ("Hungry", crate::engine::ORANGE),
        Some(HungerState::Starving) => ("Starving", crate::engine::RED),
        _ => ("", crate::engine::WHITE),
    };
    ctx.print_color(STATS_X, y, RGB::named(colour), black, text);
    y += 1;
 
    // Consumables on the number keys.
    let name = ecs.read_storage::<Name>();
    let consumables = ecs.read_storage::<Consumable>();
    let backpack = ecs.read_storage::<InBackpack>();
    let name_w = (78 - STATS_X - 3) as usize;
    let mut index = 1;
    for (carried_by, _consumable, item_name) in (&backpack, &consumables, &name).join() {
        if carried_by.owner == *player_entity && index < 10 && y < 59 {
            ctx.print_color(STATS_X, y, RGB::named(crate::engine::YELLOW), black, index.to_string());
            ctx.print_color(STATS_X + 2, y, RGB::from_f32(0.0, 1.0, 0.0), black, item_name.name.chars().take(name_w).collect::<String>());
            y += 1;
            index += 1;
        }
    }
}

fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split(' ') {
        let mut word: Vec<char> = word.chars().collect();
        while word.len() > width {
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            lines.push(word.drain(..width).collect());
        }
        let word: String = word.into_iter().collect();
        let needed = if line.is_empty() { word.chars().count() } else {line.chars().count() + 1 + word.chars().count() };
        if needed > width && !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(&word);
    }
    if !line.is_empty() || lines.is_empty() {
        lines.push(line);
    }
    lines
}

fn attribute_color(a: &Attribute) -> RGB {
    match a.modifiers {
        m if m < 0 => RGB::from_f32(1.0, 0.0, 0.0),
        0 => RGB::named(crate::engine::WHITE),
        _ => RGB::from_f32(0.0, 1.0, 0.0)
    }
}

pub fn draw_hollow_box(
    console: &mut Ctx,
    sx: i32,
    sy: i32,
    width: i32,
    height: i32,
    fg: RGB,
    bg: RGB,
) {
    use crate::engine::to_cp437;

    console.set(sx, sy, fg, bg, to_cp437('┌'));
    console.set(sx + width, sy, fg, bg, to_cp437('┐'));
    console.set(sx, sy + height, fg, bg, to_cp437('└'));
    console.set(sx + width, sy + height, fg, bg, to_cp437('┘'));
    for x in sx + 1..sx + width {
        console.set(x, sy, fg, bg, to_cp437('─'));
        console.set(x, sy + height, fg, bg, to_cp437('─'));
    }
    for y in sy + 1..sy + height {
        console.set(sx, y, fg, bg, to_cp437('│'));
        console.set(sx + width, y, fg, bg, to_cp437('│'));
    }
}

fn draw_attribute(name: &str, attribute: &Attribute, y: i32, ctx: &mut Ctx) {
    let attr_gray: RGB = RGB::from_hex("#CCCCCC").expect("Opps");
    let black = RGB::named(crate::engine::BLACK);
    ctx.print_color(50, y, attr_gray, black, name);
    let color: RGB = if attribute.modifiers < 0 {
        RGB::from_f32(1.0, 0.0, 0.0)
    } else if attribute.modifiers == 1 {
        RGB::named(crate::engine::WHITE)
    } else {
        RGB::from_f32(0.0, 1.0, 0.0)
    };

    ctx.print_color(
        67,
        y,
        color,
        black,
        &format!("{}", attribute.base + attribute.modifiers),
    );
    ctx.print_color(73, y, color, black, &format!("{}", attribute.bonus));
    if attribute.bonus > 0 {
        ctx.set(72, y, color, black, crate::engine::to_cp437('+'));
    }
}

struct ToolTip {
    lines: Vec<String>,
}

impl ToolTip {
    fn new() -> ToolTip {
        ToolTip { lines: Vec::new() }
    }

    fn add<S: ToString>(&mut self, line: S) {
        self.lines.push(line.to_string());
    }

    fn width(&self) -> i32 {
        let mut max = 0;
        for s in self.lines.iter() {
            if s.len() > max {
                max = s.len();
            }
        }
        max as i32 + 2i32
    }

    fn height(&self) -> i32 {
        self.lines.len() as i32 + 2i32
    }

    fn render(&self, ctx: &mut Ctx, x: i32, y: i32) {
        let box_gray: RGB = RGB::from_hex("#999999").expect("Opps");
        let light_gray: RGB = RGB::from_hex("#DDDDDD").expect("Opps");
        let black = RGB::named(crate::engine::BLACK);
        let white = RGB::named(crate::engine::WHITE);
        ctx.draw_box(x, y, self.width() - 1, self.height() - 1, white, box_gray);
        for (i, s) in self.lines.iter().enumerate() {
            let col = if i == 0 { white } else { light_gray };
            ctx.print_color(x + 1, y + i as i32 + 1, col, black, &s);
        }
    }
}

fn draw_tooltips(ecs: &World, ctx: &mut Ctx) {
    use crate::engine::to_cp437;

    let map = ecs.fetch::<Map>();
    let names = ecs.read_storage::<Name>();
    let hidden = ecs.read_storage::<Hidden>();
    let attributes = ecs.read_storage::<Attributes>();
    let pools = ecs.read_storage::<Pools>();

    let mouse_pos = ctx.mouse_pos();
    let mouse_map_pos = top_down::screen_to_map(ecs, mouse_pos);
    if mouse_map_pos.0 >= map.width - 1
        || mouse_map_pos.1 >= map.height - 1
        || mouse_map_pos.0 < 1
        || mouse_map_pos.1 < 1
    {
        return;
    }

    let mouse_idx = map.xy_idx(mouse_map_pos.0, mouse_map_pos.1);
    if !map.visible_tiles[mouse_idx] {
        return;
    }

    let mut on_tile: Vec<Entity> = Vec::new();
    crate::spatial::for_each_tile_content(mouse_idx, |e| on_tile.push(e));
    on_tile.sort_by_key(|e| e.id());

    let mut tip_boxes: Vec<ToolTip> = Vec::new();
    for entity in on_tile {
        if hidden.get(entity).is_some() {
            continue;
        }
        if let Some(name) = names.get(entity) {
            let mut tip = ToolTip::new();
            tip.add(name.name.to_string());

            let attr = attributes.get(entity);
            if let Some(attr) = attr {
                let mut s = "".to_string();
                if attr.might.bonus < 0 {
                    s += "Weak. "
                };
                if attr.might.bonus > 0 {
                    s += "Strong. "
                };
                if attr.quickness.bonus < 0 {
                    s += "Clumsy. "
                };
                if attr.quickness.bonus > 0 {
                    s += "Agile. "
                };
                if attr.fitness.bonus < 0 {
                    s += "Unhealthy. "
                };
                if attr.fitness.bonus > 0 {
                    s += "Healthy. "
                };
                if attr.intelligence.bonus < 0 {
                    s += "Unintelligent. "
                };
                if attr.intelligence.bonus > 0 {
                    s += "Smart. "
                };
                if s.is_empty() {
                    s = "Quite Average".to_string();
                }
                tip.add(s);
            }

            let stat = pools.get(entity);
            if let Some(stat) = stat {
                tip.add(format!("Level: {}", stat.level));
            }

            tip_boxes.push(tip);
        }
    }

    if tip_boxes.is_empty() {
        return;
    }

    let box_gray: RGB = RGB::from_hex("#999999").expect("Opps");
    let white = RGB::named(crate::engine::WHITE);

    let arrow;
    let arrow_x;
    let arrow_y = mouse_pos.1;
    if mouse_pos.0 < 40 {
        arrow = to_cp437('→');
        arrow_x = mouse_pos.0 - 1;
    } else {
        arrow = to_cp437('←');
        arrow_x = mouse_pos.0 + 1;
    }
    ctx.set(arrow_x, arrow_y, white, box_gray, arrow);

    let mut total_height = 0;
    for tt in tip_boxes.iter() {
        total_height += tt.height();
    }

    let mut y = mouse_pos.1 - (total_height / 2);
    while y + (total_height / 2) > 50 {
        y -= 1;
    }

    for tt in tip_boxes.iter() {
        let x = if mouse_pos.0 < 40 {
            mouse_pos.0 - (1 + tt.width())
        } else {
            mouse_pos.0 + (1 + tt.width())
        };
        tt.render(ctx, x, y);
        y += tt.height();
    }
}

pub fn show_inventory(gs: &mut State, ctx: &mut Ctx) -> (ItemMenuResult, Option<Entity>) {
    let player_entity = gs.ecs.fetch::<Entity>();
    let names = gs.ecs.read_storage::<Name>();
    let backpack = gs.ecs.read_storage::<InBackpack>();
    let entities = gs.ecs.entities();

    let inventory = (&backpack, &names)
        .join()
        .filter(|item| item.0.owner == *player_entity);
    let count = inventory.count();

    let mut y = (25 - (count) / 2) as i32;
    ctx.draw_box(
        15,
        y - 2,
        31,
        (count + 3) as i32,
        RGB::named(crate::engine::WHITE),
        RGB::named(crate::engine::BLACK),
    );
    ctx.print_color(
        18,
        y - 2,
        RGB::named(crate::engine::YELLOW),
        RGB::named(crate::engine::BLACK),
        "Inventory",
    );
    ctx.print_color(
        18,
        y + count as i32 + 1,
        RGB::named(crate::engine::YELLOW),
        RGB::named(crate::engine::BLACK),
        "Escape to cancel",
    );

    let mut equippable: Vec<Entity> = Vec::new();
    let mut j = 0;
    for (entity, _pack, name) in (&entities, &backpack, &names)
        .join()
        .filter(|item| item.1.owner == *player_entity)
    {
        ctx.set(
            17,
            y,
            RGB::named(crate::engine::WHITE),
            RGB::named(crate::engine::BLACK),
            crate::engine::to_cp437('('),
        );
        ctx.set(
            18,
            y,
            RGB::named(crate::engine::YELLOW),
            RGB::named(crate::engine::BLACK),
            97 + j as crate::engine::FontCharType,
        );
        ctx.set(
            19,
            y,
            RGB::named(crate::engine::WHITE),
            RGB::named(crate::engine::BLACK),
            crate::engine::to_cp437(')'),
        );

        ctx.print(21, y, &name.name.to_string());
        equippable.push(entity);
        y += 1;
        j += 1;
    }

    match ctx.key {
        None => (ItemMenuResult::NoResponse, None),
        Some(key) => match key {
            Key::Escape => (ItemMenuResult::Cancel, None),
            _ => {
                let selection = crate::engine::letter_to_option(key);
                if selection > -1 && selection < count as i32 {
                    return (
                        ItemMenuResult::Selected,
                        Some(equippable[selection as usize]),
                    );
                }
                (ItemMenuResult::NoResponse, None)
            }
        },
    }
}

pub fn drop_item_menu(gs: &mut State, ctx: &mut Ctx) -> (ItemMenuResult, Option<Entity>) {
    let player_entity = gs.ecs.fetch::<Entity>();
    let names = gs.ecs.read_storage::<Name>();
    let backpack = gs.ecs.read_storage::<InBackpack>();
    let entities = gs.ecs.entities();

    let inventory = (&backpack, &names)
        .join()
        .filter(|item| item.0.owner == *player_entity);
    let count = inventory.count();

    let mut y = (25 - (count) / 2) as i32;
    ctx.draw_box(
        15,
        y - 2,
        31,
        (count + 3) as i32,
        RGB::named(crate::engine::WHITE),
        RGB::named(crate::engine::BLACK),
    );
    ctx.print_color(
        18,
        y - 2,
        RGB::named(crate::engine::YELLOW),
        RGB::named(crate::engine::BLACK),
        "Drop Which Item?",
    );
    ctx.print_color(
        18,
        y + count as i32 + 1,
        RGB::named(crate::engine::YELLOW),
        RGB::named(crate::engine::BLACK),
        "Escape to cancel",
    );

    let mut equippable: Vec<Entity> = Vec::new();
    let mut j = 0;
    for (entity, _pack, name) in (&entities, &backpack, &names)
        .join()
        .filter(|item| item.1.owner == *player_entity)
    {
        ctx.set(
            17,
            y,
            RGB::named(crate::engine::WHITE),
            RGB::named(crate::engine::BLACK),
            crate::engine::to_cp437('('),
        );
        ctx.set(
            18,
            y,
            RGB::named(crate::engine::YELLOW),
            RGB::named(crate::engine::BLACK),
            97 + j as crate::engine::FontCharType,
        );
        ctx.set(
            19,
            y,
            RGB::named(crate::engine::WHITE),
            RGB::named(crate::engine::BLACK),
            crate::engine::to_cp437(')'),
        );

        ctx.print(21, y, &name.name.to_string());
        equippable.push(entity);
        y += 1;
        j += 1;
    }

    match ctx.key {
        None => (ItemMenuResult::NoResponse, None),
        Some(key) => match key {
            Key::Escape => (ItemMenuResult::Cancel, None),
            _ => {
                let selection = crate::engine::letter_to_option(key);
                if selection > -1 && selection < count as i32 {
                    return (
                        ItemMenuResult::Selected,
                        Some(equippable[selection as usize]),
                    );
                }
                (ItemMenuResult::NoResponse, None)
            }
        },
    }
}

pub fn remove_item_menu(gs: &mut State, ctx: &mut Ctx) -> (ItemMenuResult, Option<Entity>) {
    let player_entity = gs.ecs.fetch::<Entity>();
    let names = gs.ecs.read_storage::<Name>();
    let backpack = gs.ecs.read_storage::<Equipped>();
    let entities = gs.ecs.entities();

    let inventory = (&backpack, &names)
        .join()
        .filter(|item| item.0.owner == *player_entity);
    let count = inventory.count();

    let mut y = (25 - (count) / 2) as i32;
    ctx.draw_box(
        15,
        y - 2,
        31,
        (count + 3) as i32,
        RGB::named(crate::engine::WHITE),
        RGB::named(crate::engine::BLACK),
    );
    ctx.print_color(
        18,
        y - 2,
        RGB::named(crate::engine::YELLOW),
        RGB::named(crate::engine::BLACK),
        "Remove Which Item?",
    );
    ctx.print_color(
        18,
        y + count as i32 + 1,
        RGB::named(crate::engine::YELLOW),
        RGB::named(crate::engine::BLACK),
        "Escape to cancel",
    );

    let mut equippable: Vec<Entity> = Vec::new();
    let mut j = 0;
    for (entity, _pack, name) in (&entities, &backpack, &names)
        .join()
        .filter(|item| item.1.owner == *player_entity)
    {
        ctx.set(
            17,
            y,
            RGB::named(crate::engine::WHITE),
            RGB::named(crate::engine::BLACK),
            crate::engine::to_cp437('('),
        );
        ctx.set(
            18,
            y,
            RGB::named(crate::engine::YELLOW),
            RGB::named(crate::engine::BLACK),
            97 + j as crate::engine::FontCharType,
        );
        ctx.set(
            19,
            y,
            RGB::named(crate::engine::WHITE),
            RGB::named(crate::engine::BLACK),
            crate::engine::to_cp437(')'),
        );

        ctx.print(21, y, &name.name.to_string());
        equippable.push(entity);
        y += 1;
        j += 1;
    }

    match ctx.key {
        None => (ItemMenuResult::NoResponse, None),
        Some(key) => match key {
            Key::Escape => (ItemMenuResult::Cancel, None),
            _ => {
                let selection = crate::engine::letter_to_option(key);
                if selection > -1 && selection < count as i32 {
                    return (
                        ItemMenuResult::Selected,
                        Some(equippable[selection as usize]),
                    );
                }
                (ItemMenuResult::NoResponse, None)
            }
        },
    }
}

pub fn ranged_target(gs: &mut State, ctx: &mut Ctx, range: i32) -> (ItemMenuResult, Option<Point>) {
    let (min_x, max_x, min_y, max_y) = top_down::get_screen_bounds(&gs.ecs, ctx);
    let player_entity = gs.ecs.fetch::<Entity>();
    let player_pos = gs.ecs.fetch::<Point>();
    let viewsheds = gs.ecs.read_storage::<Viewshed>();

    ctx.print_color(
        5,
        0,
        RGB::named(crate::engine::YELLOW),
        RGB::named(crate::engine::BLACK),
        "Select Target:",
    );

    let mut available_cells = Vec::new();
    let visible = viewsheds.get(*player_entity);
    if let Some(visible) = visible {
        for idx in visible.visible_tiles.iter() {
            let distance = crate::engine::DistanceAlg::Pythagoras.distance2d(*player_pos, *idx);
            if distance <= range as f32 {
                let screen_x = idx.x - min_x;
                let screen_y = idx.y - min_y;
                if screen_x > 1
                    && screen_x < (max_x - min_x) - 1
                    && screen_y > 1
                    && screen_y < (max_y - min_y) - 1
                {
                    top_down::map_set_bg(ctx, screen_x, screen_y, RGB::named(crate::engine::BLUE));
                    available_cells.push(idx);
                }
            }
        }
    } else {
        return (ItemMenuResult::Cancel, None);
    }

    let mouse_map_pos = top_down::screen_to_map(&gs.ecs, ctx.mouse_pos());
    let cursor = (mouse_map_pos.0 - min_x, mouse_map_pos.1 - min_y);
    let mut valid_target = false;
    for idx in available_cells.iter() {
        if idx.x == mouse_map_pos.0 && idx.y == mouse_map_pos.1 {
            valid_target = true;
        }
    }
    if valid_target {
        top_down::map_set_bg(ctx, cursor.0, cursor.1, RGB::named(crate::engine::CYAN));
        if ctx.left_click {
            return (
                ItemMenuResult::Selected,
                Some(Point::new(mouse_map_pos.0, mouse_map_pos.1)),
            );
        }
    } else {
        top_down::map_set_bg(ctx, cursor.0, cursor.1, RGB::named(crate::engine::RED));
        if ctx.left_click {
            return (ItemMenuResult::Cancel, None);
        }
    }
    (ItemMenuResult::NoResponse, None)
}

pub fn game_over(ctx: &mut Ctx) -> GameOverResult {
    ctx.print_color_centered(
        15,
        RGB::named(crate::engine::YELLOW),
        RGB::named(crate::engine::BLACK),
        "Your journey has ended!",
    );
    ctx.print_color_centered(
        17,
        RGB::named(crate::engine::WHITE),
        RGB::named(crate::engine::BLACK),
        "One day, they will tell stories about you...",
    );
    ctx.print_color_centered(
        18,
        RGB::named(crate::engine::WHITE),
        RGB::named(crate::engine::BLACK),
        "Sadly, that day is not today...",
    );

    ctx.print_color_centered(
        20,
        RGB::named(crate::engine::MAGENTA),
        RGB::named(crate::engine::BLACK),
        "Press any key to return to the menu",
    );

    match ctx.key {
        None => GameOverResult::NoSelection,
        Some(_) => GameOverResult::QuitToMenu,
    }
}

#[derive(PartialEq, Clone, Copy)]
pub enum CheatMenuResult {
    NoResponse,
    Cancel,
    TeleportToExit,
}

pub fn show_cheat_mode(_gs: &mut State, ctx: &mut Ctx) -> CheatMenuResult {
    let count = 2;
    let y = (25 - (count / 2)) as i32;
    ctx.draw_box(
        15,
        y - 2,
        31,
        (count + 3) as i32,
        RGB::named(crate::engine::WHITE),
        RGB::named(crate::engine::BLACK),
    );
    ctx.print_color(
        18,
        y - 2,
        RGB::named(crate::engine::YELLOW),
        RGB::named(crate::engine::BLACK),
        "Cheating Mode!",
    );
    ctx.print_color(
        18,
        y + count as i32 + 1,
        RGB::named(crate::engine::YELLOW),
        RGB::named(crate::engine::BLACK),
        "Escape to Cancel",
    );

    ctx.set(
        17,
        y,
        RGB::named(crate::engine::WHITE),
        RGB::named(crate::engine::BLACK),
        crate::engine::to_cp437('('),
    );
    ctx.set(
        18,
        y,
        RGB::named(crate::engine::YELLOW),
        RGB::named(crate::engine::BLACK),
        crate::engine::to_cp437('T'),
    );
    ctx.set(
        19,
        y,
        RGB::named(crate::engine::WHITE),
        RGB::named(crate::engine::BLACK),
        crate::engine::to_cp437(')'),
    );

    ctx.print(21, y, "Teleport to exit");

    match ctx.key {
        None => CheatMenuResult::NoResponse,
        Some(key) => match key {
            Key::T => CheatMenuResult::TeleportToExit,
            Key::Escape => CheatMenuResult::Cancel,
            _ => CheatMenuResult::NoResponse,
        },
    }
}

const QUIT_AVAILABLE: bool = !cfg!(target_arch = "wasm32");

pub fn main_menu(gs: &mut State, ctx: &mut Ctx) -> MainMenuResult {
    let runstate = gs.ecs.fetch::<RunState>();
    let save_exists = super::saveload_system::does_save_exist();
    let assets = gs.ecs.fetch::<RexAssets>();
    ctx.render_xp_sprite(&assets.menu, 0, 0);

    ctx.draw_box_double(
        24,
        18,
        31,
        10,
        RGB::named(crate::engine::WHEAT),
        RGB::named(crate::engine::BLACK),
    );

    ctx.print_color_centered(
        20,
        RGB::named(crate::engine::YELLOW),
        RGB::named(crate::engine::BLACK),
        "Text Based Roguelike",
    );
    ctx.print_color_centered(
        21,
        RGB::named(crate::engine::CYAN),
        RGB::named(crate::engine::BLACK),
        "By Camden Tuttle",
    );
    ctx.print_color_centered(
        22,
        RGB::named(crate::engine::GRAY),
        RGB::named(crate::engine::BLACK),
        "Use UP/Down Arrows and Enter",
    );

    let mut y = 24;
    if let RunState::MainMenu {
        menu_selection: selection,
    } = *runstate
    {
        if selection == MainMenuSelection::NewGame {
            ctx.print_color_centered(
                y,
                RGB::named(crate::engine::MAGENTA),
                RGB::named(crate::engine::BLACK),
                "Begin New Game",
            );
        } else {
            ctx.print_color_centered(
                y,
                RGB::named(crate::engine::WHITE),
                RGB::named(crate::engine::BLACK),
                "Begin New Game",
            );
        }
        y += 1;
        if save_exists {
            if selection == MainMenuSelection::LoadGame {
                ctx.print_color_centered(
                    y,
                    RGB::named(crate::engine::MAGENTA),
                    RGB::named(crate::engine::BLACK),
                    "Load Game",
                );
            } else {
                ctx.print_color_centered(
                    y,
                    RGB::named(crate::engine::WHITE),
                    RGB::named(crate::engine::BLACK),
                    "Load Game",
                );
            }
            y += 1;
        }

        if QUIT_AVAILABLE {
            if selection == MainMenuSelection::Quit {
                ctx.print_color_centered(
                    y,
                    RGB::named(crate::engine::MAGENTA),
                    RGB::named(crate::engine::BLACK),
                    "Quit",
                );
            } else {
                ctx.print_color_centered(
                    y,
                    RGB::named(crate::engine::WHITE),
                    RGB::named(crate::engine::BLACK),
                    "Quit",
                );
            }
        }

        match ctx.key {
            None => {
                return MainMenuResult::NoSelection {
                    selected: selection,
                };
            }
            Some(key) => match key {
                Key::Escape => {
                    let selected = if QUIT_AVAILABLE {
                        MainMenuSelection::Quit
                    } else {
                        selection
                    };
                    return MainMenuResult::NoSelection { selected };
                }
                Key::Up => {
                    let mut newselection;
                    match selection {
                        MainMenuSelection::NewGame => newselection = MainMenuSelection::Quit,
                        MainMenuSelection::LoadGame => newselection = MainMenuSelection::NewGame,
                        MainMenuSelection::Quit => newselection = MainMenuSelection::LoadGame,
                    }
                    if newselection == MainMenuSelection::LoadGame && !save_exists {
                        newselection = MainMenuSelection::NewGame;
                    }
                    if newselection == MainMenuSelection::Quit && !QUIT_AVAILABLE {
                        newselection = if save_exists {
                            MainMenuSelection::LoadGame
                        } else {
                            MainMenuSelection::NewGame
                        };
                    }
                    return MainMenuResult::NoSelection {
                        selected: newselection,
                    };
                }
                Key::Down => {
                    let mut newselection;
                    match selection {
                        MainMenuSelection::NewGame => newselection = MainMenuSelection::LoadGame,
                        MainMenuSelection::LoadGame => newselection = MainMenuSelection::Quit,
                        MainMenuSelection::Quit => newselection = MainMenuSelection::NewGame,
                    }
                    if newselection == MainMenuSelection::LoadGame && !save_exists {
                        newselection = MainMenuSelection::Quit;
                    }
                    if newselection == MainMenuSelection::Quit && !QUIT_AVAILABLE {
                        newselection = MainMenuSelection::NewGame;
                    }
                    return MainMenuResult::NoSelection {
                        selected: newselection,
                    };
                }
                Key::Return => {
                    return MainMenuResult::Selected {
                        selected: selection,
                    };
                }
                _ => {
                    return MainMenuResult::NoSelection {
                        selected: selection,
                    };
                }
            },
        }
    }
    MainMenuResult::NoSelection {
        selected: MainMenuSelection::NewGame,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
 
    #[test]
    fn log_lines_wrap_at_spaces_to_the_column() {
        assert_eq!(wrap("You hit the goblin for 5 hp.", 12), vec!["You hit the", "goblin for 5", "hp."]);
        assert_eq!(wrap("short", 12), vec!["short"]);
        assert_eq!(wrap("", 12), vec![""]);
        // A word longer than the column is split.
        assert_eq!(wrap("aaaaaaaaaaaaaaa bb", 6), vec!["aaaaaa", "aaaaaa", "aaa bb"]);
        for line in wrap("The quick brown fox jumps over the lazy dog again and again", 10) {
            assert!(line.chars().count() <= 10, "{line:?}");
        }
    }
}