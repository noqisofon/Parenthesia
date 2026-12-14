//! キーワード会話のデータとロジック。
//! ECS には依存しない純粋なデータ構造なので、単体テストしやすい。
//!
//! 話題はすべて文字列キーで扱う。Scheme 側のシンボル `name` は "name" になる。
//! 特別な意味を持つキーは次の3つ:
//! - `greeting`: 話しかけたときの第一声
//! - `default`: どの話題にも当たらなかったときの返答
//! - `bye`: 会話を終える話題。返答を表示したあと会話を閉じる

use std::collections::HashMap;

pub const GREETING: &str = "greeting";
pub const DEFAULT: &str = "default";
pub const BYE: &str = "bye";

/// 入力そのものとしては受け付けない予約キー。
/// (「greeting」と打っても第一声は返さない)
const RESERVED: [&str; 2] = [GREETING, DEFAULT];

/// 入力やキーの表記ゆれを吸収する。前後の空白を除き、英字は小文字にする。
pub fn normalize(s: &str) -> String {
    s.trim().to_lowercase()
}

/// NPC 1人分の会話テーブル。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DialogueTable {
    /// 話題キー -> 返答(複数行)
    topics: HashMap<String, Vec<String>>,
    /// この NPC だけの別名 -> 話題キー
    aliases: HashMap<String, String>,
}

impl DialogueTable {
    /// 話題を追加する。`keys` の先頭が話題キー、残りはその別名になる。
    pub fn insert(&mut self, keys: &[String], lines: Vec<String>) {
        let Some((topic, rest)) = keys.split_first() else {
            return;
        };
        let topic = normalize(topic);
        for alias in rest {
            self.aliases.insert(normalize(alias), topic.clone());
        }
        self.topics.insert(topic, lines);
    }

    pub fn lines(&self, topic: &str) -> Option<&[String]> {
        self.topics.get(topic).map(Vec::as_slice)
    }

    pub fn greeting(&self) -> Option<&[String]> {
        self.lines(GREETING)
    }

    /// 入力を話題キーに解決する。
    ///
    /// 1. 完全一致(話題キー、この NPC の別名、全体の別名の順)
    /// 2. 入力に含まれる語のうち最も長いもの(「川について」→「川」)
    ///
    /// 見つからなければ None。
    pub fn resolve(&self, input: &str, global: &KeywordAliases) -> Option<String> {
        let input = normalize(input);
        if input.is_empty() {
            return None;
        }
        let words = self
            .topics
            .keys()
            .filter(|k| !RESERVED.contains(&k.as_str()))
            .map(|k| (k.as_str(), k.as_str()))
            .chain(self.aliases.iter().map(|(a, t)| (a.as_str(), t.as_str())))
            .chain(global.0.iter().map(|(a, t)| (a.as_str(), t.as_str())));

        let mut best: Option<(&str, &str)> = None;
        for (word, topic) in words {
            if word == input {
                return Some(topic.to_string());
            }
            // 英字1文字のような短すぎる語で部分一致すると誤爆するので除外する
            let long_enough = word.chars().count() >= 2 || !word.is_ascii();
            if long_enough
                && input.contains(word)
                && best.is_none_or(|(b, _)| word.chars().count() > b.chars().count())
            {
                best = Some((word, topic));
            }
        }
        best.map(|(_, topic)| topic.to_string())
    }

    /// 入力に対する返答を決める。
    pub fn reply(&self, input: &str, global: &KeywordAliases) -> Reply {
        match self.resolve(input, global) {
            Some(topic) if topic == BYE => Reply::Bye(self.lines(BYE).unwrap_or_default().to_vec()),
            Some(topic) if self.topics.contains_key(&topic) => {
                Reply::Lines(self.topics[&topic].clone())
            }
            _ => Reply::Unknown(self.lines(DEFAULT).unwrap_or_default().to_vec()),
        }
    }
}

/// 全 NPC 共通の別名(例: 「名前」→ name)。Scheme の set-keyword-aliases で設定する。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KeywordAliases(pub HashMap<String, String>);

impl KeywordAliases {
    pub fn insert(&mut self, alias: &str, topic: &str) {
        self.0.insert(normalize(alias), normalize(topic));
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    /// 話題に対する返答。
    Lines(Vec<String>),
    /// 別れの挨拶。表示したら会話を終える。
    Bye(Vec<String>),
    /// 知らない話題。default の返答(なければ空)。
    Unknown(Vec<String>),
}

/// 返答の一部分。`[川]` のように角括弧で囲んだ語はキーワードとして扱う。
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub text: String,
    pub keyword: bool,
}

/// 返答の文字列をキーワードとそれ以外に分ける。閉じていない `[` はそのまま文字として残す。
pub fn parse_markup(line: &str) -> Vec<Segment> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(open) = rest.find('[') {
        let Some(close) = rest[open + 1..].find(']') else {
            break;
        };
        let word = &rest[open + 1..open + 1 + close];
        if open > 0 {
            out.push(Segment {
                text: rest[..open].to_string(),
                keyword: false,
            });
        }
        if !word.is_empty() {
            out.push(Segment {
                text: word.to_string(),
                keyword: true,
            });
        }
        rest = &rest[open + close + 2..];
    }
    if !rest.is_empty() {
        out.push(Segment {
            text: rest.to_string(),
            keyword: false,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    fn sample() -> (DialogueTable, KeywordAliases) {
        let mut t = DialogueTable::default();
        t.insert(&s(&["greeting"]), s(&["やあ。"]));
        t.insert(&s(&["name"]), s(&["アルバートじゃ。"]));
        t.insert(&s(&["bye"]), s(&["またな。"]));
        t.insert(&s(&["default"]), s(&["さあのう。"]));
        t.insert(&s(&["川", "かわ"]), s(&["[王様]に知らせねば。"]));
        t.insert(&s(&["王様"]), s(&["北の城におられる。"]));
        let mut g = KeywordAliases::default();
        g.insert("名前", "name");
        g.insert("さようなら", "bye");
        g.insert("仕事", "job");
        (t, g)
    }

    #[test]
    fn resolves_exact_alias_and_partial() {
        let (t, g) = sample();
        assert_eq!(t.resolve("名前", &g).as_deref(), Some("name"));
        assert_eq!(t.resolve(" NAME ", &g).as_deref(), Some("name"));
        assert_eq!(t.resolve("かわ", &g).as_deref(), Some("川"));
        assert_eq!(t.resolve("川について", &g).as_deref(), Some("川"));
        assert_eq!(t.resolve("", &g), None);
        assert_eq!(t.resolve("天気", &g), None);
        // 予約キーは直接打っても当たらない
        assert_eq!(t.resolve("greeting", &g), None);
    }

    #[test]
    fn reply_kinds() {
        let (t, g) = sample();
        assert_eq!(t.reply("名前", &g), Reply::Lines(s(&["アルバートじゃ。"])));
        assert_eq!(t.reply("さようなら", &g), Reply::Bye(s(&["またな。"])));
        assert_eq!(t.reply("天気", &g), Reply::Unknown(s(&["さあのう。"])));
        // 全体の別名はあるがこの NPC に話題がない
        assert_eq!(t.reply("仕事", &g), Reply::Unknown(s(&["さあのう。"])));
    }

    #[test]
    fn markup_splits_keywords() {
        assert_eq!(
            parse_markup("最近は[川]が[王様]の"),
            vec![
                Segment {
                    text: "最近は".into(),
                    keyword: false
                },
                Segment {
                    text: "川".into(),
                    keyword: true
                },
                Segment {
                    text: "が".into(),
                    keyword: false
                },
                Segment {
                    text: "王様".into(),
                    keyword: true
                },
                Segment {
                    text: "の".into(),
                    keyword: false
                },
            ]
        );
        assert_eq!(
            parse_markup("閉じない[かっこ"),
            vec![Segment {
                text: "閉じない[かっこ".into(),
                keyword: false
            }]
        );
        assert!(parse_markup("").is_empty());
    }
}
