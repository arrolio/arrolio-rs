use arrolio::content::Content;
use arrolio::webpub::render_manifest;
use serde_json::Value;

fn sample_content() -> Content {
    serde_json::from_str(
        r#"{
            "schema": "arrolio.content",
            "schema_version": "0.1.0",
            "meta": {"id": "wp-1", "title": "Webpub Sample", "lang": "en"},
            "body": [
                {
                    "type": "section",
                    "id": "sec-1",
                    "level": 1,
                    "title": [{"type": "text", "text": "First"}],
                    "blocks": [
                        {
                            "type": "section",
                            "id": "sec-1-1",
                            "level": 2,
                            "title": [{"type": "text", "text": "Nested"}],
                            "blocks": []
                        }
                    ]
                },
                {
                    "type": "section",
                    "id": "sec-2",
                    "level": 1,
                    "title": [{"type": "text", "text": "Second"}],
                    "blocks": []
                }
            ]
        }"#,
    )
    .expect("content fixture")
}

#[test]
fn manifest_has_metadata_reading_order_resources_and_links() {
    let manifest = render_manifest(&sample_content()).unwrap();
    let value: Value = serde_json::from_str(&manifest).unwrap();

    assert_eq!(
        value["@context"],
        "https://readium.org/webpub-manifest/context.jsonld"
    );
    assert_eq!(value["metadata"]["@type"], "http://schema.org/Book");
    assert_eq!(value["metadata"]["title"], "Webpub Sample");
    assert_eq!(value["metadata"]["identifier"], "urn:arrolio:wp-1");
    assert_eq!(value["metadata"]["language"], "en");
    assert_eq!(value["metadata"]["modified"], "2000-01-01T00:00:00Z");
    assert_eq!(value["readingOrder"][0]["href"], "content.xhtml");
    assert_eq!(value["readingOrder"][0]["type"], "text/html");
    assert_eq!(value["resources"][0]["href"], "style.css");
    assert_eq!(value["resources"][0]["type"], "text/css");
    assert_eq!(value["links"][0]["rel"], "self");
    assert_eq!(value["links"][0]["href"], "manifest.jsonld");
    assert_eq!(value["links"][0]["type"], "application/webpub+json");
}

#[test]
fn manifest_toc_nests_headings_by_level() {
    let manifest = render_manifest(&sample_content()).unwrap();
    let value: Value = serde_json::from_str(&manifest).unwrap();

    let toc = value["toc"].as_array().expect("toc");
    assert_eq!(toc.len(), 2);
    assert_eq!(toc[0]["href"], "content.xhtml#sec-1");
    assert_eq!(toc[0]["title"], "First");
    assert_eq!(toc[0]["children"][0]["href"], "content.xhtml#sec-1-1");
    assert_eq!(toc[0]["children"][0]["title"], "Nested");
    assert!(toc[0]["children"][0].get("children").is_none());
    assert_eq!(toc[1]["href"], "content.xhtml#sec-2");
    assert_eq!(toc[1]["title"], "Second");
    assert!(toc[1].get("children").is_none());
}

#[test]
fn manifest_is_deterministic_and_newline_terminated() {
    let content = sample_content();
    let first = render_manifest(&content).unwrap();
    let second = render_manifest(&content).unwrap();
    assert_eq!(first, second);
    assert!(first.ends_with('\n'));
}

#[test]
fn manifest_derives_a_deterministic_identifier_without_meta_id() {
    let content: Content = serde_json::from_str(
        r#"{
            "schema": "arrolio.content",
            "schema_version": "0.1.0",
            "meta": {"title": "No Id", "lang": "fr"},
            "body": []
        }"#,
    )
    .unwrap();
    let manifest = render_manifest(&content).unwrap();
    let value: Value = serde_json::from_str(&manifest).unwrap();
    let identifier = value["metadata"]["identifier"].as_str().unwrap();
    assert!(identifier.starts_with("urn:arrolio:doc:"));
    assert!(value.get("toc").is_none());
}
