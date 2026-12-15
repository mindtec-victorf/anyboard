pub const ICONS: [&str; 6] = ["drive", "figma", "globe", "chat", "doc", "link"];

const KNOWN: [(&str, &str); 16] = [
    ("drive.google.com", "drive"),
    ("dropbox.com", "drive"),
    ("onedrive.live.com", "drive"),
    ("sharepoint.com", "drive"),
    ("figma.com", "figma"),
    ("docs.google.com", "doc"),
    ("notion.so", "doc"),
    ("notion.site", "doc"),
    ("confluence.com", "doc"),
    ("chat.whatsapp.com", "chat"),
    ("whatsapp.com", "chat"),
    ("wa.me", "chat"),
    ("slack.com", "chat"),
    ("teams.microsoft.com", "chat"),
    ("discord.com", "chat"),
    ("discord.gg", "chat"),
];

/// Returns the site of an address in lowercase, without scheme, credentials, port, path or a leading `www.`: `https://www.Figma.com:443/file/x` gives `figma.com`; "" when there is none.
pub fn host(url: &str) -> String {
    let rest = url.trim().split_once("://").map_or(url, |(_, r)| r);
    let auth = rest.split(['/', '?', '#', '\\']).next().unwrap_or("");
    let h = auth.rsplit('@').next().unwrap_or("").split(':').next().unwrap_or("").to_ascii_lowercase();
    h.strip_prefix("www.").map(str::to_string).unwrap_or(h)
}

/// Returns the icon suggested for a link from its site alone (nothing is fetched): a known site or one of its subdomains gets its icon, any other site `globe`.
pub fn icon_for(url: &str) -> &'static str {
    let h = host(url);
    KNOWN.iter().find(|(d, _)| h == *d || h.ends_with(&format!(".{d}"))).map_or("globe", |(_, i)| i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_site_picks_the_icon() {
        assert_eq!(host("https://www.Figma.com:443/file/x?a=1"), "figma.com");
        assert_eq!(host("http://ana@drive.google.com/x"), "drive.google.com");
        assert_eq!(icon_for("https://drive.google.com/drive/folders/1"), "drive");
        assert_eq!(icon_for("https://docs.google.com/document/d/1"), "doc");
        assert_eq!(icon_for("https://acme.slack.com/archives/C1"), "chat");
        assert_eq!(icon_for("https://padariatrigofino.com.br"), "globe");
        assert_eq!(icon_for("https://notfigma.com"), "globe");
    }
}
