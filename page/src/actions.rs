use crate::api::{ops, ApiErr};
use crate::dom::{el, modal};
use crate::i18n::{t, tf};
use crate::ui::agent_icon;
use crate::val::{get, s};
use serde_json::{json, Value};

/// Asks whether to deliver a card an agent holds: the agent with its icon, the card (number and title) and what delivering does (the card goes to Done and the agent's claim ends); true for Deliver, false for Cancel, Esc or a click outside.
async fn ask_deliver(agent: &str, card: &Value) -> bool {
    let (agent, id, title) = (agent.to_string(), s(card, "id"), s(card, "title"));
    modal(move |close| {
        let (c1, c2) = (close.clone(), close);
        el("div.dialog.deliver").a("role", "dialog").a("aria-modal", "true").a("aria-label", t("deliver.title"))
            .c(el("div.who-head").c(el("span.badge").c(agent_icon(&agent))).c(el("div").c(el("h3").c(t("deliver.title"))).c(el("div.muted").c(tf("deliver.body", &[("agent", &agent)])))))
            .c(el("div.mini").c(el("span.num").c(format!("#{id}"))).c(el("span.tt1").c(title)))
            .c(el("p.muted").c(tf("deliver.what", &[("agent", &agent)])))
            .c(el("div.acts")
                .c(el("button.btn.g").on("click", move |_| c1(Value::Bool(false))).c(t("ui.cancel")))
                .c(el("button.btn").on("click", move |_| c2(Value::Bool(true))).c(t("deliver.yes"))))
            .e()
    })
    .await
        == Value::Bool(true)
}

/// Returns the board a write about `card` belongs to: its own board (`source_board`) when it shows in For you (`view` is `user`), else `view`.
pub fn target_board(view: &str, card: &Value) -> String {
    match s(card, "source_board") {
        b if view == "user" && !b.is_empty() => b,
        _ => view.to_string(),
    }
}

/// Moves a card to a column (and rank, when given) on `board` (`user` for For you). When an agent holds the card and the move goes to Done, asks first (see `ask_deliver`) and, on yes, sends the move again with `force`. Returns the server answer, or None when the person said no.
pub async fn move_card(board: &str, card: &str, status: &str, rank: Option<f64>) -> Result<Option<Value>, ApiErr> {
    let mut op = json!({"op": "move", "card": card, "status": status});
    if let Some(r) = rank {
        op["rank"] = crate::val::num(r);
    }
    match ops(board, vec![op.clone()]).await {
        Ok(v) => Ok(Some(v)),
        Err(e) => {
            let agent = s(get(get(&e.body, "card"), "claimed_by"), "agent");
            if e.status != 409 || status != "done" || agent.is_empty() {
                return Err(e);
            }
            if !ask_deliver(&agent, get(&e.body, "card")).await {
                return Ok(None);
            }
            op["force"] = json!(true);
            ops(board, vec![op]).await.map(Some)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::target_board;
    use serde_json::json;

    #[test]
    fn a_for_you_card_is_written_on_its_own_board() {
        assert_eq!(target_board("user", &json!({"source_board": "casa"})), "casa");
        assert_eq!(target_board("casa", &json!({})), "casa");
    }
}
