//! Scheme (Steel) 側の API。
//! ここで登録する関数はすべて ScriptCommand をキューに積むだけで、ECS には触れない。
//! ランタイム(UI やキー操作)も同じ ScriptCommand を積むので、裏口はない。

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use bevy::prelude::*;
use steel::rerrs::{ErrorKind, SteelErr};
use steel::rvals::SteelVal;
use steel::steel_vm::engine::Engine;
use steel::steel_vm::register_fn::RegisterFn;

use crate::dialogue::DialogueTable;

/// スクリプトのパスを上書きする環境変数。
const SCRIPT_ENV: &str = "PARENTHESIA_SCRIPT";

/// スクリプトのパス。環境変数 PARENTHESIA_SCRIPT があればそれを、
/// なければビルド時の CARGO_MANIFEST_DIR 基準の scripts/main.scm を使う。
/// (実行時のカレントディレクトリには依存しない)
fn script_path() -> PathBuf {
    std::env::var_os(SCRIPT_ENV)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("scripts/main.scm"))
}

/// Scheme やランタイムから積まれるコマンド。ECS には触れず、データだけを持つ。
#[derive(Debug)]
pub enum ScriptCommand {
    SpawnNpc {
        name: String,
        x: f32,
        y: f32,
    },
    /// 日課: (時, x, y) のリスト。
    SetSchedule {
        name: String,
        entries: Vec<ScheduleEntry>,
    },
    /// NPC の会話テーブルを設定する。
    SetDialogue {
        name: String,
        table: DialogueTable,
    },
    /// 全 NPC 共通の別名を追加する: (別名, 話題キー) のリスト。
    SetKeywordAliases(Vec<(String, String)>),
    /// NPC に話しかけて会話を始める。
    TalkTo {
        name: String,
    },
    /// 会話中の NPC にキーワードを話しかける。
    SayKeyword {
        text: String,
    },
    /// 会話を終える。
    EndConversation,
    /// 時の流れの速さ(現実1秒あたりのゲーム内分数)。
    SetTimeScale(f32),
    /// ゲーム内時刻を設定する(0 以上 1440 未満の分)。
    SetTime {
        minutes: f32,
    },
}

#[derive(Debug, Clone, Copy)]
pub struct ScheduleEntry {
    pub hour: f32,
    pub pos: Vec2,
}

/// Scheme 側と Bevy 側で共有するキュー。
#[derive(Resource, Clone, Default)]
pub struct CommandQueue(Arc<Mutex<Vec<ScriptCommand>>>);

impl CommandQueue {
    pub fn push(&self, cmd: ScriptCommand) {
        self.0.lock().unwrap().push(cmd);
    }

    pub fn take(&self) -> Vec<ScriptCommand> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

/// Steel の Engine。Send ではないので NonSend リソースとして保持する。
/// 後から Scheme の関数を呼び続けるため、破棄しない。
#[allow(dead_code)]
pub struct ScriptEngine(Engine);

fn conversion_error(msg: String) -> SteelErr {
    SteelErr::new(ErrorKind::ConversionError, msg)
}

/// Steel の数値(整数・小数・有理数)を有限の f32 に変換する。
/// FromSteelVal for f64 は NumV(小数)しか受け付けないため、SteelVal で受けて自前で変換する。
pub fn to_f32(v: &SteelVal) -> Result<f32, SteelErr> {
    let val = match v {
        SteelVal::NumV(n) => *n as f32,
        SteelVal::IntV(n) => *n as f32,
        SteelVal::Rational(r) => *r.numer() as f32 / *r.denom() as f32,
        other => {
            return Err(conversion_error(format!(
                "数値が必要ですが {other} が渡されました"
            )));
        }
    };
    if !val.is_finite() {
        return Err(conversion_error(format!(
            "有限の数値が必要ですが {v} が渡されました"
        )));
    }
    Ok(val)
}

/// '((時 x y) ...) を ScheduleEntry のリストに変換する。
pub fn parse_schedule(v: &SteelVal) -> Result<Vec<ScheduleEntry>, SteelErr> {
    let list = v.list().ok_or_else(|| {
        conversion_error(format!(
            "日課は ((時 x y) ...) のリストで指定してください: {v}"
        ))
    })?;
    list.iter()
        .map(|item| {
            let triple: Vec<&SteelVal> = item
                .list()
                .ok_or_else(|| {
                    conversion_error(format!("日課の要素は (時 x y) で指定してください: {item}"))
                })?
                .iter()
                .collect();
            let [h, x, y] = triple[..] else {
                return Err(conversion_error(format!(
                    "日課の要素は (時 x y) の3要素です: {item}"
                )));
            };
            let hour = to_f32(h)?;
            if !(0.0..24.0).contains(&hour) {
                return Err(conversion_error(format!(
                    "日課の時刻は 0 以上 24 未満で指定してください: {hour}"
                )));
            }
            Ok(ScheduleEntry {
                hour,
                pos: Vec2::new(to_f32(x)?, to_f32(y)?),
            })
        })
        .collect()
}

/// 文字列かシンボルを文字列として取り出す。
fn word(v: &SteelVal) -> Option<String> {
    match v {
        SteelVal::StringV(s) | SteelVal::SymbolV(s) => Some(s.as_str().to_string()),
        _ => None,
    }
}

/// キー: 文字列・シンボル、またはそれらのリスト(先頭が話題キー、残りが別名)。
fn parse_keys(v: &SteelVal) -> Result<Vec<String>, SteelErr> {
    let bad = || {
        conversion_error(format!(
            "話題のキーは文字列・シンボル、またはそのリストで指定してください: {v}"
        ))
    };
    let keys = match v.list() {
        Some(list) => list
            .iter()
            .map(|k| word(k).ok_or_else(bad))
            .collect::<Result<_, _>>()?,
        None => vec![word(v).ok_or_else(bad)?],
    };
    if keys.is_empty() {
        return Err(bad());
    }
    Ok(keys)
}

/// '((キー "返答" ...) ...) を DialogueTable に変換する。
///
/// ```scheme
/// '((greeting "やあ。")
///   (name "アルバートじゃ。")
///   (("川" "かわ") "最近は増水しておる。" "[王様]に知らせねば。"))
/// ```
pub fn parse_dialogue(v: &SteelVal) -> Result<DialogueTable, SteelErr> {
    let list = v.list().ok_or_else(|| {
        conversion_error(format!(
            "会話は ((キー \"返答\" ...) ...) のリストで指定してください: {v}"
        ))
    })?;
    let mut table = DialogueTable::default();
    for item in list.iter() {
        let parts: Vec<&SteelVal> = item
            .list()
            .ok_or_else(|| {
                conversion_error(format!(
                    "会話の要素は (キー \"返答\" ...) で指定してください: {item}"
                ))
            })?
            .iter()
            .collect();
        let Some((key, lines)) = parts.split_first() else {
            return Err(conversion_error("会話の要素が空です".to_string()));
        };
        if lines.is_empty() {
            return Err(conversion_error(format!("返答がありません: {item}")));
        }
        let lines = lines
            .iter()
            .map(|l| match l {
                SteelVal::StringV(s) => Ok(s.as_str().to_string()),
                other => Err(conversion_error(format!(
                    "返答は文字列で指定してください: {other}"
                ))),
            })
            .collect::<Result<Vec<_>, _>>()?;
        table.insert(&parse_keys(key)?, lines);
    }
    Ok(table)
}

/// '((話題 "別名" ...) ...) を (別名, 話題) のリストに変換する。
pub fn parse_aliases(v: &SteelVal) -> Result<Vec<(String, String)>, SteelErr> {
    let list = v.list().ok_or_else(|| {
        conversion_error(format!(
            "別名は ((話題 \"別名\" ...) ...) のリストで指定してください: {v}"
        ))
    })?;
    let mut out = Vec::new();
    for item in list.iter() {
        let keys = parse_keys(item)?;
        let (topic, aliases) = keys.split_first().expect("parse_keys は空を返さない");
        out.extend(aliases.iter().map(|a| (a.clone(), topic.clone())));
    }
    Ok(out)
}

/// Engine を作り、Scheme に公開する API を登録する。
pub fn build_engine(queue: &CommandQueue) -> Engine {
    let mut engine = Engine::new();

    let q = queue.clone();
    engine.register_fn(
        "spawn-npc",
        move |name: String, x: SteelVal, y: SteelVal| -> Result<(), SteelErr> {
            q.push(ScriptCommand::SpawnNpc {
                name,
                x: to_f32(&x)?,
                y: to_f32(&y)?,
            });
            Ok(())
        },
    );

    let q = queue.clone();
    engine.register_fn(
        "set-schedule",
        move |name: String, schedule: SteelVal| -> Result<(), SteelErr> {
            let mut entries = parse_schedule(&schedule)?;
            entries.sort_by(|a, b| a.hour.total_cmp(&b.hour));
            q.push(ScriptCommand::SetSchedule { name, entries });
            Ok(())
        },
    );

    let q = queue.clone();
    engine.register_fn(
        "set-dialogue",
        move |name: String, dialogue: SteelVal| -> Result<(), SteelErr> {
            let table = parse_dialogue(&dialogue)?;
            q.push(ScriptCommand::SetDialogue { name, table });
            Ok(())
        },
    );

    let q = queue.clone();
    engine.register_fn(
        "set-keyword-aliases",
        move |aliases: SteelVal| -> Result<(), SteelErr> {
            q.push(ScriptCommand::SetKeywordAliases(parse_aliases(&aliases)?));
            Ok(())
        },
    );

    let q = queue.clone();
    engine.register_fn("talk-to", move |name: String| {
        q.push(ScriptCommand::TalkTo { name });
    });

    let q = queue.clone();
    engine.register_fn("say-keyword", move |text: String| {
        q.push(ScriptCommand::SayKeyword { text });
    });

    let q = queue.clone();
    engine.register_fn("end-conversation", move || {
        q.push(ScriptCommand::EndConversation);
    });

    let q = queue.clone();
    engine.register_fn(
        "set-time-scale",
        move |scale: SteelVal| -> Result<(), SteelErr> {
            let scale = to_f32(&scale)?;
            if scale < 0.0 {
                return Err(conversion_error(format!(
                    "時の速さは 0 以上で指定してください: {scale}"
                )));
            }
            q.push(ScriptCommand::SetTimeScale(scale));
            Ok(())
        },
    );

    let q = queue.clone();
    engine.register_fn(
        "set-time",
        move |hour: SteelVal, minute: SteelVal| -> Result<(), SteelErr> {
            let minutes = to_f32(&hour)? * 60.0 + to_f32(&minute)?;
            if !(0.0..24.0 * 60.0).contains(&minutes) {
                return Err(conversion_error(format!(
                    "時刻は 0:00 以上 24:00 未満で指定してください: {hour}:{minute}"
                )));
            }
            q.push(ScriptCommand::SetTime { minutes });
            Ok(())
        },
    );

    engine
}

/// 起動時に Engine を作って API を登録し、スクリプトを実行する。
/// Engine は NonSend リソースとして World に残す。
pub fn load_script(world: &mut World) {
    let queue = world.resource::<CommandQueue>().clone();
    let mut engine = build_engine(&queue);

    let path = script_path();
    match std::fs::read_to_string(&path) {
        Ok(src) => {
            if let Err(e) = engine.run(src) {
                error!("{} の実行に失敗: {e}", path.display());
            }
        }
        Err(e) => error!("{} を読み込めません: {e}", path.display()),
    }

    world.insert_non_send(ScriptEngine(engine));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dialogue::{KeywordAliases, Reply};

    fn eval_val(expr: &str) -> SteelVal {
        let mut engine = Engine::new();
        engine
            .run(expr.to_string())
            .unwrap()
            .into_iter()
            .next()
            .unwrap()
    }

    #[test]
    fn to_f32_accepts_int_float_and_rational() {
        assert_eq!(to_f32(&eval_val("42")).unwrap(), 42.0);
        assert_eq!(to_f32(&eval_val("-3.5")).unwrap(), -3.5);
        assert_eq!(to_f32(&eval_val("3/2")).unwrap(), 1.5);
    }

    #[test]
    fn to_f32_rejects_non_number_and_non_finite() {
        assert!(to_f32(&eval_val("\"hello\"")).is_err());
        assert!(to_f32(&SteelVal::NumV(f64::INFINITY)).is_err());
        assert!(to_f32(&SteelVal::NumV(f64::NAN)).is_err());
    }

    #[test]
    fn parse_schedule_valid_and_empty() {
        let entries = parse_schedule(&eval_val("'((6 100 0) (12.5 0 -50))")).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].hour, 6.0);
        assert_eq!(entries[0].pos, Vec2::new(100.0, 0.0));
        assert_eq!(entries[1].hour, 12.5);
        assert_eq!(entries[1].pos, Vec2::new(0.0, -50.0));

        let empty = parse_schedule(&eval_val("'()")).unwrap();
        assert!(empty.is_empty());
    }

    #[test]
    fn parse_schedule_rejects_invalid_inputs() {
        // リストではない
        assert!(parse_schedule(&eval_val("123")).is_err());
        // 要素数が3でない
        assert!(parse_schedule(&eval_val("'((6 100))")).is_err());
        assert!(parse_schedule(&eval_val("'((6 100 0 1))")).is_err());
        // 時刻が 0..24 の範囲外
        assert!(parse_schedule(&eval_val("'((-1 0 0))")).is_err());
        assert!(parse_schedule(&eval_val("'((24 0 0))")).is_err());
    }

    #[test]
    fn parse_dialogue_and_aliases() {
        let table = parse_dialogue(&eval_val(
            r#"'((greeting "やあ。")
                 (name "アルバートじゃ。")
                 (("川" "かわ") "増水しておる。" "[王様]に知らせねば。"))"#,
        ))
        .unwrap();
        assert_eq!(table.greeting(), Some(&["やあ。".to_string()][..]));

        let mut global = KeywordAliases::default();
        for (alias, topic) in parse_aliases(&eval_val(r#"'((name "名前" "なまえ"))"#)).unwrap()
        {
            global.insert(&alias, &topic);
        }
        assert_eq!(
            table.reply("なまえ", &global),
            Reply::Lines(vec!["アルバートじゃ。".into()])
        );
        assert_eq!(
            table.reply("かわ", &global),
            Reply::Lines(vec!["増水しておる。".into(), "[王様]に知らせねば。".into()])
        );
    }

    #[test]
    fn parse_dialogue_rejects_invalid_inputs() {
        assert!(parse_dialogue(&eval_val("123")).is_err());
        // 返答がない
        assert!(parse_dialogue(&eval_val("'((name))")).is_err());
        // 返答が文字列でない
        assert!(parse_dialogue(&eval_val("'((name 42))")).is_err());
        // キーが数値
        assert!(parse_dialogue(&eval_val(r#"'((42 "x"))"#)).is_err());
        // キーが空リスト
        assert!(parse_dialogue(&eval_val(r#"'(( () "x"))"#)).is_err());
    }

    #[test]
    fn api_pushes_commands_only() {
        let queue = CommandQueue::default();
        let mut engine = build_engine(&queue);
        engine
            .run(
                r#"(spawn-npc "A" 0 0)
                   (set-dialogue "A" '((name "A です")))
                   (talk-to "A")
                   (say-keyword "name")
                   (end-conversation)
                   (set-time-scale 60)
                   (set-time 23 50)"#
                    .to_string(),
            )
            .unwrap();
        let cmds = queue.take();
        assert_eq!(cmds.len(), 7);
        assert!(
            matches!(cmds[6], ScriptCommand::SetTime { minutes } if minutes == 23.0 * 60.0 + 50.0)
        );
        assert!(engine.run("(set-time 24 0)".to_string()).is_err());
        assert!(engine.run("(set-time-scale -1)".to_string()).is_err());
    }
}
