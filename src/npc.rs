//! NPC の生成と日課に沿った移動。

use bevy::prelude::*;

use crate::GameFont;
use crate::clock::GameClock;
use crate::script::{CommandQueue, ScheduleEntry, ScriptCommand};
use crate::talk::Conversation;

/// NPC の歩行速度 (px/ゲーム内1分)。時の流れを速めると歩くのも速くなる。
const NPC_SPEED_PER_GAME_MINUTE: f32 = 60.0;

#[derive(Component)]
pub struct Npc;

/// NPC の日課。時刻昇順に並べて保持する。
#[derive(Component)]
pub struct Schedule(pub Vec<ScheduleEntry>);

/// 名前で既存の NPC エンティティを検索する。
pub fn find_npc_by_name(world: &mut World, name: &str) -> Option<Entity> {
    let mut npcs = world.query_filtered::<(Entity, &Name), With<Npc>>();
    npcs.iter(world)
        .find(|(_, n)| n.as_str() == name)
        .map(|(e, _)| e)
}

/// spawn-npc。既存の NPC なら座標だけ更新する。
pub fn spawn_npc(world: &mut World, name: String, x: f32, y: f32) {
    if let Some(entity) = find_npc_by_name(world, &name) {
        // 日課で移動中の NPC がホットリロード等で初期位置へワープしないよう、
        // 日課を持たない NPC のみ座標を更新する。
        if world.get::<Schedule>(entity).is_none() {
            info!("spawn-npc (update): {name} ({x}, {y})");
            if let Some(mut tf) = world.get_mut::<Transform>(entity) {
                tf.translation.x = x;
                tf.translation.y = y;
            }
        } else {
            info!("spawn-npc (skip scheduled): {name}");
        }
        return;
    }

    info!("spawn-npc: {name} ({x}, {y})");
    let font = world.resource::<GameFont>().text_font(16.0);
    let talk_name = name.clone();
    world
        .spawn((
            Npc,
            Name::new(name.clone()),
            Sprite::from_color(Color::srgb(0.9, 0.6, 0.2), Vec2::splat(32.0)),
            Transform::from_xyz(x, y, 0.0),
            // スプライトのクリック判定には Pickable が必要
            Pickable::default(),
        ))
        .with_children(|p| {
            p.spawn((Text2d::new(name), font, Transform::from_xyz(0.0, 28.0, 1.0)));
        })
        // クリックで話しかける。ランタイムも talk-to コマンドを積むだけ。
        .observe(
            move |_: On<PointerClick>, conv: Res<Conversation>, queue: Res<CommandQueue>| {
                if !conv.is_active() {
                    queue.push(ScriptCommand::TalkTo {
                        name: talk_name.clone(),
                    });
                }
            },
        );
}

/// 現在時刻に有効な日課(時刻が現在以前の最後のエントリ。なければ前日の最後)へ歩く。
/// 会話中は時が止まるので動かない。
pub fn follow_schedule(
    time: Res<Time>,
    clock: Res<GameClock>,
    conv: Res<Conversation>,
    mut npcs: Query<(&Schedule, &mut Transform), With<Npc>>,
) {
    if conv.is_active() {
        return;
    }
    let hour = clock.hour();
    let step = NPC_SPEED_PER_GAME_MINUTE * time.delta_secs() * clock.scale;
    for (schedule, mut tf) in &mut npcs {
        let Some(active) = active_entry(&schedule.0, hour) else {
            continue;
        };
        let here = tf.translation.truncate();
        let to = active.pos - here;
        if to == Vec2::ZERO {
            continue;
        }
        let next = if to.length() <= step {
            active.pos
        } else {
            here + to.normalize() * step
        };
        tf.translation.x = next.x;
        tf.translation.y = next.y;
    }
}

/// 時刻 `hour` に有効な日課。その日の最初の予定より前なら前日の最後の予定。
fn active_entry(entries: &[ScheduleEntry], hour: f32) -> Option<&ScheduleEntry> {
    entries
        .iter()
        .rev()
        .find(|e| e.hour <= hour)
        .or(entries.last())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_entry_wraps_to_previous_day() {
        let e = |hour| ScheduleEntry {
            hour,
            pos: Vec2::ZERO,
        };
        let entries = [e(6.0), e(12.0), e(18.0)];
        assert_eq!(active_entry(&entries, 5.9).unwrap().hour, 18.0);
        assert_eq!(active_entry(&entries, 6.0).unwrap().hour, 6.0);
        assert_eq!(active_entry(&entries, 13.0).unwrap().hour, 12.0);
        assert_eq!(active_entry(&entries, 23.9).unwrap().hour, 18.0);
        assert!(active_entry(&[], 1.0).is_none());
    }
}
