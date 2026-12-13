//! OPML, the outline document feed readers export their subscriptions as and import them from.

use std::fmt::Write;

use quick_xml::escape::escape;

use crate::actions::subscriptions;

/// The account's subscriptions as an OPML 2.0 document: its unfiled feeds first, then an outline for
/// each folder around the feeds filed in it.
pub async fn export(user_id: i64) -> laravel::Result<String> {
    let mut document = String::from(concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
        "<opml version=\"2.0\">\n",
        "  <head>\n",
        "    <title>offprint subscriptions</title>\n",
        "  </head>\n",
        "  <body>\n",
    ));
    let listings = subscriptions::list(user_id).await?;
    let mut folder: Option<&str> = None;
    for listing in &listings {
        if listing.folder.as_deref() != folder {
            if folder.is_some() {
                document.push_str("    </outline>\n");
            }
            folder = listing.folder.as_deref();
            if let Some(name) = folder {
                let name = attribute(name);
                let _ = writeln!(document, "    <outline text=\"{name}\" title=\"{name}\">");
            }
        }

        let indent = if folder.is_some() { "      " } else { "    " };
        let title = attribute(&listing.title);
        let _ = write!(
            document,
            "{indent}<outline text=\"{title}\" title=\"{title}\" type=\"rss\" xmlUrl=\"{}\"",
            attribute(&listing.url)
        );
        if let Some(site_url) = &listing.site_url {
            let _ = write!(document, " htmlUrl=\"{}\"", attribute(site_url));
        }
        document.push_str("/>\n");
    }
    if folder.is_some() {
        document.push_str("    </outline>\n");
    }
    document.push_str("  </body>\n</opml>\n");

    Ok(document)
}

/// Text as an attribute value. A feed's title is the publisher's text, which can hold a character
/// XML 1.0 can't carry even as a reference, such as a control character, so those are dropped.
fn attribute(text: &str) -> String {
    let text: String = text
        .chars()
        .filter(|c| matches!(c, '\t' | '\n' | '\r' | ' '..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..))
        .collect();

    escape(text).into_owned()
}
