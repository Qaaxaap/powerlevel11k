use super::*;
use crate::escape::{BEL, CSI, ESC};
use crate::render::RenderedPrompt;

mod input;
mod state;

fn csi(body: &str) -> Vec<u8> {
    format!("{CSI}{body}").into_bytes()
}

fn osc(body: &str) -> Vec<u8> {
    format!("{}]{body}{}", char::from(ESC), char::from(BEL)).into_bytes()
}

fn rendered(header_rows: usize) -> RenderedPrompt {
    RenderedPrompt {
        header_rows,
        right_indent: 0,
        header: Vec::new(),
        input: None,
        columns: 100,
        rows: 24,
    }
}

fn acknowledged(cwd: &Path, rows: usize) -> PromptRefresh {
    let mut refresh = PromptRefresh::new();
    refresh.begin_request(2, cwd);
    refresh.record_ack(2, cwd, Some(rendered(rows)));
    refresh
}

fn rendered_with(rows: usize, header_lines: usize) -> RenderedPrompt {
    RenderedPrompt {
        header_rows: rows,
        right_indent: 0,
        header: vec![Default::default(); header_lines],
        input: None,
        columns: 100,
        rows: 24,
    }
}
