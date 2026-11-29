//! Spike 0.2 — Rune 骨架验证应用。
//! 三个验收场景：
//! 1. IME：中文输入框（composition/候选窗/全角标点/混输）
//! 2. 流式渲染：模拟 token 流追加（50-200 tok/s 等效），验证帧耗
//! 3. 长列表：1 万行滚动区域
//! 运行：cargo run -p spike-shell；headless 验证：-- --snap spike.png

#![forbid(unsafe_code)]

use rune::tok::{self, type_};
use rune::{col, el, row, text, text_input, AppSpec, Cx, El, KeyEvent, ScrollSpec, TextEdit, Tx};
use std::time::Duration;

const STREAM_PIECES: &[&str] = &[
    "我来", "帮你", "分析", "这个", "问题。", "\n\n", "首先", "，", "我们", "需要", "理解",
    " **Rune** ", "的", "渲染", "管线", "：", "commit", " → ", "layout", " → ", "paint",
    " → ", "present", "。", "\n", "每个", "token", "追加", "都会", "触发", "一次", "视图",
    "重建", "，", "所以", "流式", "场景", "的", "帧耗", "取决于", "增量", "布局", "的", "成本",
    "。", "\n\n", "The quick brown fox jumps over the lazy dog. ", "混合", "English", "和",
    "中文", "测试", "排版", "。", "1 + 1 = 2", "，", "全角标点", "，", "。", "；", "！", "？",
];

struct State {
    input: TextEdit,
    streamed: String,
    stream_pos: usize,
    streaming: bool,
    frames: u64,
    rows: Vec<String>,
}

impl State {
    fn new() -> State {
        State {
            input: TextEdit::default(),
            streamed: String::new(),
            stream_pos: 0,
            streaming: true,
            frames: 0,
            rows: (0..10_000).map(|i| format!("会话行 {}——虚拟滚动测试条目，包含中文 mixed content {}", i, i % 97)).collect(),
        }
    }
}

fn poll(s: &mut State, _clock: f64, tx: &mut Tx) -> bool {
    s.frames += 1;
    if s.streaming {
        // 每帧追加 1-3 个 piece，模拟高速 token 流
        for _ in 0..3 {
            if s.stream_pos < STREAM_PIECES.len() * 40 {
                s.streamed.push_str(STREAM_PIECES[s.stream_pos % STREAM_PIECES.len()]);
                s.stream_pos += 1;
            } else {
                s.streaming = false;
                break;
            }
        }
        if s.streaming {
            tx.wake_after(Duration::from_millis(16));
        }
        return true;
    }
    false
}

fn view(s: &State, _: &mut Cx<State>) -> El {
    let t = tok::theme(true);

    let input = text_input(&s.input, type_::BODY.lh(24.0))
        .key("ime-input")
        .label("中文输入测试")
        .color(t.text)
        .placeholder("输入中文测试 IME（拼音/候选窗/全角标点）…", t.text_secondary)
        .on_edit(|s: &mut State| &mut s.input)
        .on_input_key(|_s: &mut State, ev: &KeyEvent, _tx: &mut Tx| {
            let _ = ev;
            false
        });

    let stream_area = col()
        .key("stream-scroll")
        .scroll(ScrollSpec::default())
        .w_full()
        .h_full()
        .pad(12.0)
        .child(text(s.streamed.clone()).font(type_::BODY).color(t.text).w_full());

    let list_rows = s.rows.iter().take(200).fold(col().w_full().gap(2.0), |c, line| {
        c.child(text(line.clone()).font(type_::BODY).color(t.text_secondary))
    });
    let list = col()
        .key("row-scroll")
        .scroll(ScrollSpec::default())
        .w_full()
        .h_full()
        .pad(8.0)
        .child(list_rows);

    col()
        .w_full()
        .h_full()
        .fill(t.bg)
        .pad(16.0)
        .gap(12.0)
        .child(text("Spike 0.2 — Rune 骨架验证").font(type_::TITLE).color(t.text))
        .child(row().w_full().child(el().w_full().child(input)))
        .child(text(format!("流式输出（{} 字符，streaming={}）", s.streamed.len(), s.streaming)).font(type_::CAPTION).color(t.text_secondary))
        .child(el().w_full().weight(1.0).child(stream_area))
        .child(text("长列表（前 200 行渲染）").font(type_::CAPTION).color(t.text_secondary))
        .child(el().w_full().weight(1.0).child(list))
}

fn main() {
    rune::run(AppSpec::<State> {
        poll: Some(poll),
        scenes: &[("filled", |s| {
            s.input.text = "你好，世界！Hello, 混合输入测试。".to_string();
        })],
        ..AppSpec::new("DSH Rune Spike", (900.0, 800.0), State::new, view)
    });
}
