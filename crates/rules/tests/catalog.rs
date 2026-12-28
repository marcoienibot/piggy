use piggy_rules::{CATALOG, Counting, Service, find};

#[test]
fn every_platform_of_both_services() {
    let limits = |service| -> Vec<_> {
        CATALOG
            .iter()
            .filter(|rules| rules.service == service)
            .map(|rules| (rules.platform.id, rules.text_limit.unwrap()))
            .collect()
    };
    // https://developers.buffer.com/guides/character-limits.md#limit-per-network
    let mut buffer = limits(Service::Buffer);
    buffer.sort();
    assert_eq!(
        buffer,
        [
            ("bluesky", 300),
            ("facebook", 5_000),
            ("gmb", 1_500),
            ("instagram", 2_200),
            ("linkedin", 3_000),
            ("mastodon", 500),
            ("pinterest", 500),
            ("substack", 10_000),
            ("threads", 500),
            ("tiktok", 4_000),
            ("x", 280),
            ("youtube", 5_000),
        ]
    );
    // https://docs.postiz.com/general/platforms/overview#every-platform
    let mut postiz = limits(Service::Postiz);
    postiz.sort();
    assert_eq!(
        postiz,
        [
            ("bluesky", 300),
            ("devto", 100_000),
            ("discord", 1_980),
            ("dribbble", 40_000),
            ("facebook", 63_206),
            ("farcaster", 800),
            ("gmb", 1_500),
            ("hashnode", 10_000),
            ("instagram", 2_200),
            ("instagram-standalone", 2_200),
            ("kick", 500),
            ("lemmy", 10_000),
            ("linkedin", 3_000),
            ("linkedin-page", 3_000),
            ("listmonk", 300_000),
            ("mastodon", 500),
            ("medium", 100_000),
            ("mewe", 63_206),
            ("moltbook", 300),
            ("nostr", 100_000),
            ("pinterest", 500),
            ("reddit", 10_000),
            ("skool", 50_000),
            ("slack", 400_000),
            ("telegram", 4_096),
            ("threads", 500),
            ("tiktok", 2_000),
            ("tiktok-business", 2_000),
            ("tumblr", 32_768),
            ("twitch", 500),
            ("vk", 2_048),
            ("whop", 50_000),
            ("wordpress", 100_000),
            ("x", 280),
            ("youtube", 5_000),
        ]
    );
}

#[test]
fn services_have_their_own_names_for_platforms() {
    for (service, identifier, name) in [
        (Service::Buffer, "twitter", "X"),
        (Service::Buffer, "googlebusiness", "Google Business Profile"),
        (Service::Postiz, "x", "X"),
        (Service::Postiz, "gmb", "Google Business Profile"),
        (Service::Postiz, "wrapcast", "Farcaster"),
        (Service::Postiz, "warpcast", "Farcaster"),
    ] {
        assert_eq!(find(service, identifier).unwrap().platform.name, name);
    }
    assert!(find(Service::Buffer, "reddit").is_none());
    assert!(find(Service::Postiz, "substack").is_none());
}

#[test]
fn postiz_counts_like_its_code() {
    let counting = |platform| find(Service::Postiz, platform).unwrap().counting;
    assert_eq!(counting("x"), Counting::X);
    assert_eq!(counting("threads"), Counting::CodePoints);
    assert_eq!(counting("bluesky"), Counting::Utf16);
}
