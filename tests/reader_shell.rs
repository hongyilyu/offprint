//! The web reader's HTML shell and its built assets. These tests need `npm run build` to have run.

use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

#[laravel::test]
async fn every_reader_page_answers_with_the_shell_under_a_strict_policy(app: Application) {
    for path in ["/app", "/app/", "/app/feeds/123", "/app/entries/9?all=1", "/app/x/y"] {
        let response = app.get(path).await;

        assert_shell(&response, path);
    }
}

#[laravel::test]
async fn the_root_sends_browsers_to_the_reader(app: Application) {
    app.get("/").await.assert_redirect_to("/app");
}

#[laravel::test]
async fn the_shell_loads_its_script_and_stylesheet_from_the_embedded_build(app: Application) {
    let shell = app.get("/app").await.text();

    let script = attribute_after(&shell, "<script type=\"module\" crossorigin src=\"");
    let stylesheet = attribute_after(&shell, "<link rel=\"stylesheet\" crossorigin href=\"");
    assert!(script.starts_with("/vendor/reader/assets/") && stylesheet.starts_with("/vendor/reader/assets/"));

    app.get(script)
        .await
        .assert_ok()
        .assert_header("content-type", "text/javascript");
    app.get(stylesheet)
        .await
        .assert_ok()
        .assert_header("content-type", "text/css");
    app.get(attribute_after(&shell, "<link rel=\"icon\" href=\""))
        .await
        .assert_ok()
        .assert_header("content-type", "image/x-icon");
    app.get("/vendor/reader/assets/missing.js").await.assert_not_found();
}

#[laravel::test]
async fn the_shell_is_served_only_under_its_policy(app: Application) {
    for path in [
        "/vendor/reader/index.html",
        "/vendor/reader/shell/index.html",
        "/vendor/shell/index.html",
    ] {
        app.get(path).await.assert_not_found();
    }
}

#[laravel::test]
async fn links_in_articles_and_link_controls_look_like_links(app: Application) {
    let shell = app.get("/app").await.text();
    let css = app
        .get(attribute_after(&shell, "<link rel=\"stylesheet\" crossorigin href=\""))
        .await
        .text();

    for selector in [".article-body a", ".link"] {
        let declarations = declarations_for(&css, selector);
        assert!(
            declarations
                .iter()
                .any(|block| block.contains("color:var(--color-accent)"))
                && declarations
                    .iter()
                    .any(|block| block.contains("text-decoration:underline")),
            "{selector} has the accent colour and an underline: {declarations:?}"
        );
    }
}

#[laravel::test]
async fn article_bodies_space_nested_paragraphs_and_keep_images_in_the_line(app: Application) {
    let shell = app.get("/app").await.text();
    let css = app
        .get(attribute_after(&shell, "<link rel=\"stylesheet\" crossorigin href=\""))
        .await
        .text();

    let nested = css
        .split('}')
        .filter_map(|rule| rule.rsplit_once('{'))
        .find(|(head, _)| head.contains(".article-body :where(p,"));
    assert!(
        nested.is_some_and(|(head, declarations)| head.contains("blockquote")
            && head.contains(":not(:first-child)")
            && declarations.contains("margin-top")),
        "paragraphs inside blockquotes, list items and wrappers get a top margin: {nested:?}"
    );
    assert!(
        declarations_for(&css, ".article-body img")
            .iter()
            .any(|block| block.contains("display:inline-block")),
        "images stay in the line of text, as emoji images do"
    );
}

fn assert_shell(response: &TestResponse, path: &str) {
    assert_eq!(response.status(), StatusCode::OK, "GET {path}: {}", response.text());
    response
        .assert_header("content-type", "text/html; charset=utf-8")
        .assert_header_contains("content-security-policy", "script-src 'self';")
        .assert_header_contains("content-security-policy", "img-src 'self' https: http:;")
        .assert_header_contains("content-security-policy", "connect-src 'self';")
        .assert_header_contains("content-security-policy", "frame-ancestors 'none'")
        .assert_header("referrer-policy", "no-referrer")
        .assert_see_html("<div id=\"app\"></div>");
    assert!(!response.text().contains("<script>"), "GET {path} has no inline script");
}

/// The value of the attribute that starts right after `prefix` in the shell's HTML.
fn attribute_after<'a>(html: &'a str, prefix: &str) -> &'a str {
    let start = html.find(prefix).unwrap_or_else(|| panic!("the shell has `{prefix}`")) + prefix.len();

    &html[start..start + html[start..].find('"').unwrap()]
}

/// The declaration blocks of every rule in minified CSS whose selector list names `selector`.
fn declarations_for<'a>(css: &'a str, selector: &str) -> Vec<&'a str> {
    css.split('}')
        .filter_map(|rule| rule.rsplit_once('{'))
        .filter(|(head, _)| {
            let selectors = head.rsplit('{').next().unwrap_or(head);
            selectors.split(',').any(|candidate| candidate.trim() == selector)
        })
        .map(|(_, declarations)| declarations)
        .collect()
}
