use crate::dom::{enc, listen, window};

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Route {
    pub name: String,
    pub board: Option<String>,
    pub card: Option<String>,
}

/// Decodes a URL component, keeping it as it is when it is not valid encoding.
fn dec(s: &str) -> String {
    crate::dom::dec(s).unwrap_or_else(|| s.to_string())
}

/// Reads a location hash: `#/` home, `#/b/<board>` a board, `#/b/<board>/c/<card>` a card over its board, `#/for-you` the For you board (board `user`), `#/for-you/c/<card>` a card over For you, `#/hoje` Today (also `#/today`), `#/prazos` My deadlines (also from the older `#/deadlines`), `#/limpeza` the cleanup (also `#/cleanup`), `#/for-you/d/<board>/<card>/<n>` the decision question n of a card led to (its board is `<board>:<card>#<n>`); anything else is home.
pub fn parse(hash: &str) -> Route {
    let h = hash.strip_prefix('#').unwrap_or(hash);
    let h = h.strip_prefix('/').unwrap_or(h);
    let p: Vec<String> = h.split('/').filter(|x| !x.is_empty()).map(dec).collect();
    let at = |i: usize| p.get(i).cloned();
    if p.first().map(String::as_str) == Some("b") && p.len() > 1 {
        let card = if at(2).as_deref() == Some("c") { at(3) } else { None };
        return Route { name: "board".into(), board: at(1), card };
    }
    if let [a, d, b, c, n] = &p[..] {
        if a == "for-you" && d == "d" {
            return Route { name: "decision".into(), board: Some(format!("{b}:{c}#{n}")), card: None };
        }
    }
    if p.first().map(String::as_str) == Some("for-you") {
        let card = if at(1).as_deref() == Some("c") { at(2) } else { None };
        return Route { name: "foryou".into(), board: Some("user".into()), card };
    }
    if matches!(p.first().map(String::as_str), Some("hoje" | "today")) {
        return Route { name: "today".into(), ..Route::default() };
    }
    if matches!(p.first().map(String::as_str), Some("prazos" | "deadlines")) {
        return Route { name: "deadlines".into(), ..Route::default() };
    }
    if matches!(p.first().map(String::as_str), Some("limpeza" | "cleanup")) {
        return Route { name: "cleanup".into(), ..Route::default() };
    }
    Route { name: "home".into(), ..Route::default() }
}

/// Returns the hash of a route.
pub fn hash_of(r: &Route) -> String {
    let card = r.card.as_ref().map(|c| format!("/c/{}", enc(c))).unwrap_or_default();
    match r.name.as_str() {
        "foryou" => format!("#/for-you{card}"),
        "today" => "#/hoje".into(),
        "deadlines" => "#/prazos".into(),
        "cleanup" => "#/limpeza".into(),
        "decision" => format!("#/for-you/d/{}", r.board.as_deref().unwrap_or("").split([':', '#']).map(enc).collect::<Vec<_>>().join("/")),
        "board" => format!("#/b/{}{card}", enc(r.board.as_deref().unwrap_or(""))),
        _ => "#/".into(),
    }
}

/// Returns the current location hash.
pub fn current() -> String {
    window().location().hash().unwrap_or_default()
}

/// Navigates to a hash; the `hashchange` listener renders it.
pub fn go(h: &str) {
    if current() != h {
        let _ = window().location().set_hash(h);
    }
}

/// Navigates to a route (see `go`).
pub fn go_to(r: &Route) {
    go(&hash_of(r));
}

/// Calls `f` with the parsed route now and after every hash change; every hash change first closes the open menu and popovers (see `menu::close_all`).
pub fn on_route(f: impl Fn(Route) + 'static) {
    let f = std::rc::Rc::new(f);
    let g = f.clone();
    listen(&window(), "hashchange", false, move |_| {
        crate::menu::close_all();
        g(parse(&current()));
    });
    f(parse(&current()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_parse_to_routes() {
        assert_eq!(parse("#/b/checkout/c/3"), Route { name: "board".into(), board: Some("checkout".into()), card: Some("3".into()) });
        assert_eq!(parse("#/for-you"), Route { name: "foryou".into(), board: Some("user".into()), card: None });
        assert_eq!(parse("#/for-you/c/checkout:4").card.as_deref(), Some("checkout:4"));
        assert_eq!(parse("#/prazos"), Route { name: "deadlines".into(), ..Route::default() });
        assert_eq!(parse("#/deadlines").name, "deadlines");
        assert_eq!(hash_of(&parse("#/prazos")), "#/prazos");
        assert_eq!((parse("#/hoje").name, hash_of(&parse("#/today"))), ("today".to_string(), "#/hoje".to_string()));
        assert_eq!((parse("#/cleanup").name, hash_of(&parse("#/cleanup"))), ("cleanup".to_string(), "#/limpeza".to_string()));
        assert_eq!(parse("#/for-you/d/casa/fase-2/13"), Route { name: "decision".into(), board: Some("casa:fase-2#13".into()), card: None });
        assert_eq!(hash_of(&parse("#/for-you/d/casa/fase-2/13")), "#/for-you/d/casa/fase-2/13");
        assert_eq!(parse("#/").name, "home");
        assert_eq!(parse("#/b").name, "home");
        assert_eq!(parse("").name, "home");
    }
}
