//! Articles on Dev.to and in WordPress: a draft comes first, and then it is published by its id. Both networks are fake
//! ones here.

use std::io::Cursor;

use image::{ImageFormat, RgbImage};
use tokio::sync::oneshot;

use super::{
    backups::sent,
    bluesky_posts::{IMAGE_END, IMAGE_START, NOTE, TURNED},
    connections::capture_log,
    devto::Article,
    direct::Setup,
    fake::{Fake, FormFile, KEY, NEW_KEY, Reaction, works},
    mastodon::OTHER_KEY,
    media::{MP4, upload},
    publishing::{later, publish},
    sync::{Browser, id, save, segment, with_id},
    wordpress::{self, NEW_PASSWORD, OTHER_PASSWORD, PASSWORD, Page},
    *,
};
use crate::{
    auth::lock,
    time::{to_iso, unix_now},
};

/// What the two have in common.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Network {
    Devto,
    WordPress,
}

use Network::{Devto, WordPress};

const NETWORKS: [Network; 2] = [Devto, WordPress];

impl Network {
    fn name(self) -> &'static str {
        match self {
            Devto => "Dev.to",
            WordPress => "WordPress",
        }
    }

    /// The request that creates the draft.
    fn draft(self) -> &'static str {
        match self {
            Devto => "POST /api/articles",
            WordPress => "POST /wp/v2/posts",
        }
    }

    /// The one that publishes the first draft, or changes it.
    fn publish(self) -> &'static str {
        match self {
            Devto => "PUT /api/articles/101",
            WordPress => "POST /wp/v2/posts/501",
        }
    }

    fn first_id(self) -> &'static str {
        match self {
            Devto => "101",
            WordPress => "501",
        }
    }

    fn settings(self) -> Value {
        match self {
            Devto => json!({ "title": "Our bread", "ai_disclosure_level": "no_ai" }),
            WordPress => json!({ "title": "Our bread" }),
        }
    }

    async fn setup(self) -> Setup {
        self.setup_with(|_| ()).await
    }

    async fn setup_with(self, change: impl Fn(&mut services::Options)) -> Setup {
        let connect = async |browser: &Browser<'_>, fake: &Fake| match self {
            Devto => browser.connect_devto(fake, KEY).await,
            WordPress => browser.connect_wordpress(fake, PASSWORD).await,
        };
        Setup::connect(change, connect).await
    }

    /// An error as the API writes it.
    fn error(self, status: u16, message: &str) -> Reaction {
        let error = match self {
            Devto => json!({ "error": message, "status": status }),
            WordPress => wordpress::problem_json(status, "rest_some_error", message),
        };
        Reaction::Answer(status, &[], error)
    }

    /// The titles of what everybody can see.
    fn published(self, fake: &Fake) -> Vec<String> {
        let service = fake.service();
        let titles = match self {
            Devto => service.devto.published(),
            WordPress => service.wordpress.published(),
        };
        titles.into_iter().map(str::to_owned).collect()
    }

    /// How many there are, also drafts.
    fn count(self, fake: &Fake) -> usize {
        let service = fake.service();
        match self {
            Devto => service.devto.articles.len(),
            WordPress => service.wordpress.posts.len(),
        }
    }

    /// The user publishes the first draft at the network. On Dev.to, they give it the title for that.
    fn publish_by_hand(self, fake: &Fake) {
        let mut service = fake.service();
        match self {
            Devto => {
                let article = &mut service.devto.articles[0];
                (article.title, article.published_at) = ("Our bread".into(), Some(unix_now()));
            }
            WordPress => {
                let page = &mut service.wordpress.posts[0];
                (page.status, page.at) = ("publish".into(), Some(unix_now()));
            }
        }
    }

    /// Somebody changes the first article so that Piggy cannot tell what became of it. Returns what it says about that.
    fn change_by_hand(self, fake: &Fake) -> &'static str {
        let mut service = fake.service();
        match self {
            Devto => {
                service.devto.articles[0].published_at = later();
                "Dev.to has this article, but somebody gave it another time there."
            }
            WordPress => {
                service.wordpress.posts[0].status = "private".into();
                "WordPress has this post, but somebody made it private or gave it another time there."
            }
        }
    }

    fn forget_all(self, fake: &Fake) {
        let mut service = fake.service();
        match self {
            Devto => service.devto.articles.clear(),
            WordPress => service.wordpress.posts.clear(),
        }
    }

    /// Something else that the user published just now.
    fn add(self, fake: &Fake, title: &str, text: &str) {
        let mut service = fake.service();
        match self {
            Devto => service.devto.articles.push(Article::new(900, title, text)),
            WordPress => {
                let text = format!("<p>{text}</p>\n");
                let page = Page::new(900, title, &text);
                service.wordpress.posts.push(page);
            }
        }
    }
}

impl Setup {
    /// Publishes an article with this text, and returns the id of the post.
    async fn article(&self, network: Network, text: &str, at: Option<i64>) -> String {
        let post = self.browser().draft(text, &[&self.channel]).await;
        self.article_again(network, &post, text, at).await;
        post
    }

    async fn article_again(&self, network: Network, post: &str, text: &str, at: Option<i64>) {
        let request = publish(post, text, at, &[&self.channel]);
        self.article_with(request, network.settings()).await;
    }

    /// Publishes it again with another text.
    async fn article_changed(
        &self,
        network: Network,
        post: &str,
        [old, new]: [&str; 2],
        at: Option<i64>,
    ) {
        let change = save(post, &[segment(post, old)], &[segment(post, new)]);
        self.browser().push(change).await;
        self.article_again(network, post, new, at).await;
    }

    /// Sends the request with these settings.
    async fn article_with(&self, mut request: Value, settings: Value) {
        let browser = self.browser();
        browser
            .push(with_id(json!({
                "type": "save_settings", "post": request["post"], "channel": self.channel,
                "settings": settings,
            })))
            .await;
        request["deliveries"][0]["settings"] = settings;
        assert_eq!(browser.push(request).await.0, Value::Null);
    }
}

impl Browser<'_> {
    async fn log_in(&self, form: Value) -> Response<Body> {
        self.send(Method::POST, "/api/accounts", form.to_string())
            .await
    }

    async fn connect_article(&self, fake: &Fake, form: Value) -> String {
        let mut response = self.log_in(form).await;
        let account = json_body(&mut response).await;
        fake.take();
        account["channel"].as_str().expect("an account").to_owned()
    }

    async fn connect_devto(&self, fake: &Fake, key: &str) -> String {
        self.connect_article(fake, json!({ "network": "devto", "key": key }))
            .await
    }

    async fn connect_wordpress(&self, fake: &Fake, password: &str) -> String {
        self.connect_article(fake, site(fake, password)).await
    }
}

fn site(fake: &Fake, password: &str) -> Value {
    json!({
        "network": "wordpress", "server": fake.url.as_str(), "username": "bakery", "password": password,
    })
}

#[tokio::test]
async fn an_account_on_devto_becomes_a_channel() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    let form = json!({ "network": "devto", "key": format!(" {KEY}\n") });
    let account = json_body(&mut browser.log_in(form).await).await;
    assert_eq!(fake.take(), ["GET /api/users/me"]);
    let channel = account["channel"].as_str().unwrap();
    assert_eq!(
        account,
        json!({
            "channel": channel, "network": "devto", "checked_at": account["checked_at"], "error": null,
        })
    );
    assert_eq!(
        browser.channel_data(channel).await,
        json!({
            "service": "direct", "platform": "devto", "name": "The Bakery", "handle": "bakery",
            "kind": null, "state": "ready", "note": null, "text_limit": null, "reminders": "never",
            "default_reminder": false, "slots": null, "boards": null, "schema": null, "tools": [],
            "defaults": {},
        })
    );
    assert_eq!(browser.connect_devto(&fake, NEW_KEY).await, channel);
    let cafe = browser.connect_devto(&fake, OTHER_KEY).await;
    assert_ne!(cafe, channel);
    // It has no other name.
    assert_eq!(browser.channel_data(&cafe).await["name"], "cafe");
}

#[tokio::test]
async fn a_site_becomes_a_channel() {
    let fake = Fake::start().await;
    let server = Server::new();
    let browser = Browser::first(&server).await;
    // People copy the address of a page of WordPress.
    let mut form = site(&fake, PASSWORD);
    form["server"] = format!(" {}wp-admin/profile.php?a=b#c ", fake.url).into();
    let account = json_body(&mut browser.log_in(form).await).await;
    assert_eq!(fake.take(), ["GET /", "GET /wp/v2/users/me"]);
    let channel = account["channel"].as_str().unwrap();
    assert_eq!(
        account,
        json!({
            "channel": channel, "network": "wordpress", "server": fake.url.as_str(),
            "username": "bakery", "checked_at": account["checked_at"], "error": null,
        })
    );
    let data = browser.channel_data(channel).await;
    let tools = json!([{
        "name": "categories", "description": "Lists the categories of the site", "params": [],
    }]);
    for (name, value) in [
        ("service", json!("direct")),
        ("platform", json!("wordpress")),
        ("name", json!("Tom's Bakery")),
        ("handle", json!("bakery@bakery.example/blog")),
        ("text_limit", Value::Null),
        ("tools", tools),
    ] {
        assert_eq!(data[name], value, "{name}");
    }

    // The same site, although it moved to https and shows its API in another way since.
    fake.service().wordpress.home = "http://bakery.example/blog/".into();
    fake.service().wordpress.is_plain = true;
    let again = browser.connect_wordpress(&fake, NEW_PASSWORD).await;
    assert_eq!(again, channel);
    // Another site at the same address.
    fake.service().wordpress.home = "https://cafe.example".into();
    let cafe = browser.connect_wordpress(&fake, PASSWORD).await;
    assert_ne!(cafe, channel);
}

#[tokio::test]
async fn a_key_of_devto_that_does_not_work_is_not_stored() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    for (key, problem) in [
        (" ", "Enter the API key."),
        ("a\nb", "This is not an API key."),
        (
            "wrong",
            "Dev.to does not accept this API key. Copy it again from the settings of Dev.to.",
        ),
    ] {
        let form = json!({ "network": "devto", "key": key });
        let response = browser.log_in(form).await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error(response).await, problem, "{key}");
    }
    assert_eq!(browser.rows("channel").await, []);
}

#[tokio::test]
async fn a_login_of_a_site_that_does_not_work_is_not_stored() {
    let fake = Fake::start().await;
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let url = fake.url.as_str();
    let no_address = "Enter the address of your site. It starts with https://, such as https://blog.example.com.";
    let wrong = "WordPress does not accept this username with this application password. The password that you log in with does not work here.";
    for (address, username, password, problem) in [
        ("", "bakery", PASSWORD, no_address),
        ("ftp://blog.example", "bakery", PASSWORD, no_address),
        // Everybody on the way could read the password.
        ("http://blog.example", "bakery", PASSWORD, no_address),
        (
            "https://me:secret@blog.example",
            "bakery",
            PASSWORD,
            no_address,
        ),
        (url, " ", PASSWORD, "Enter your username."),
        (url, "bakery", " ", "Enter the application password."),
        (url, "bakery", "wrong", wrong),
        (url, "cafe", PASSWORD, wrong),
        (
            "http://localhost:1",
            "bakery",
            PASSWORD,
            "WordPress cannot be reached at the moment.",
        ),
    ] {
        let response = browser
            .log_in(json!({
                "network": "wordpress", "server": address, "username": username, "password": password,
            }))
            .await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error(response).await, problem, "{address} {password}");
    }

    let refused = async |change: fn(&mut wordpress::WordPress)| {
        fake.service().wordpress = wordpress::WordPress::default();
        change(&mut fake.service().wordpress);
        error(browser.log_in(site(&fake, PASSWORD)).await).await
    };
    assert_eq!(
        refused(|site| site.has_passwords = false).await,
        "This site has no application passwords. It needs WordPress 5.6 and https for them, and a plugin can turn them off."
    );
    assert_eq!(
        refused(|site| site.hides_login = true).await,
        "The web server of this site does not hand the login over to WordPress. Whoever runs it has to let the Authorization header through."
    );
    // Somebody who can only write drafts, and PHP for somebody who can do nothing.
    let cannot = "This user cannot publish posts on the site. That takes the role of an author, an editor or an administrator.";
    let writes =
        |site: &mut wordpress::WordPress| site.capabilities = json!({ "edit_posts": true });
    assert_eq!(refused(writes).await, cannot);
    assert_eq!(refused(|site| site.capabilities = json!([])).await, cannot);

    fake.service().wordpress = wordpress::WordPress::default();
    let nothing =
        "There is no WordPress at this address. Enter the address of the front page of your site.";
    for (reaction, problem) in [
        (
            Reaction::Answer(200, &[], json!({ "name": "A blog" })),
            nothing,
        ),
        (Reaction::Answer(404, &[], json!("<html>")), nothing),
        (
            Reaction::Answer(401, &[], json!("<html>")),
            "This site wants a login even before the one of WordPress, and Piggy cannot use both.",
        ),
    ] {
        fake.next("GET /", reaction);
        let response = browser.log_in(site(&fake, PASSWORD)).await;
        assert_eq!(error(response).await, problem);
        // Nobody got the password.
        let service = fake.service();
        let asked = service.requests.iter().rev().take(2);
        assert!(asked.clone().all(|request| request.name == "GET /"));
        assert!(
            !asked
                .clone()
                .any(|request| request.headers.contains_key("authorization"))
        );
    }
    assert_eq!(browser.rows("channel").await, []);

    // A plugin shows the API only to users.
    fake.service().wordpress.is_closed = true;
    browser.connect_wordpress(&fake, PASSWORD).await;
}

#[tokio::test]
async fn a_password_of_a_site_is_not_sent_to_another_one() {
    let (fake, other) = (Fake::start().await, Fake::start().await);
    let location: &'static str = String::leak(format!("{}wp-json/", other.url));
    let headers: &'static [_] = Vec::leak(vec![("location", location)]);
    let server = Server::new();
    let browser = Browser::first(&server).await;
    for _ in 0..2 {
        fake.next("GET /", Reaction::Answer(301, headers, json!({})));
    }
    let target = other.url.as_str().trim_end_matches('/');
    assert_eq!(
        error(browser.log_in(site(&fake, PASSWORD)).await).await,
        format!(
            "The address of WordPress leads to {target}. Piggy does not send the application password there. If that is the right address, enter it instead."
        )
    );
    assert_eq!(other.take(), [""; 0]);
}

/// A post with three images, of which the first one is the cover.
async fn with_images(setup: &Setup) -> (String, Value) {
    let browser = setup.browser();
    let images = [id(), id(), id()];
    for image in &images {
        upload(&browser, image, [IMAGE_START, IMAGE_END].concat()).await;
    }
    let post = browser.draft("Look", &[&setup.channel]).await;
    let with_media = json!({ "id": post, "text": "**Look**\nhere", "media_ids": images });
    browser
        .push(save(&post, &[segment(&post, "Look")], &[with_media]))
        .await;
    let alt_texts = ["A loaf", "A [big]\nloaf \"<1 kg\"", ""];
    let media = images.iter().zip(alt_texts);
    let media: Vec<Value> = media
        .map(|(image, alt_text)| json!({ "id": image, "alt_text": alt_text }))
        .collect();
    for file in &media {
        let alt_text = json!({
            "type": "save_alt_text", "media": file["id"], "post": post, "base": "", "text": file["alt_text"],
        });
        browser.push(with_id(alt_text)).await;
    }
    let mut request = publish(&post, "**Look**\nhere", None, &[&setup.channel]);
    request["deliveries"][0]["segments"][0]["media"] = media.into();
    (post, request)
}

/// Takes the images of [`with_images`] out of the post again, and changes its text.
async fn without_images(setup: &Setup, post: &str, request: &Value) {
    let media = &request["deliveries"][0]["segments"][0]["media"];
    let files = media.as_array().unwrap().iter();
    let ids: Vec<&Value> = files.clone().map(|file| &file["id"]).collect();
    let before = json!({ "id": post, "text": "**Look**\nhere", "media_ids": ids });
    let mut change = save(post, &[before], &[segment(post, "Fresh cake")]);
    change["alt_texts"] = files
        .map(|file| (file["id"].as_str().unwrap(), file["alt_text"].clone()))
        .collect();
    assert_eq!(setup.browser().push(change).await.0, Value::Null);
}

#[tokio::test]
async fn an_article_goes_out_with_everything() {
    let setup = Devto.setup().await;
    let fake = &setup.fake;
    let (post, request) = with_images(&setup).await;
    let settings = json!({
        "title": "Our bread", "tags": ["bread", "baking"], "ai_disclosure_level": "some_ai",
        "description": "How we bake", "series": "Bakery", "canonical": "https://bakery.example/bread",
    });
    setup.article_with(request.clone(), settings).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["error"], Value::Null);
    assert_eq!(delivery["url"], "https://dev.to/bakery/article-101");
    assert_eq!(delivery["remote_id"], "101");
    assert!((unix_now() - delivery["published_at"].as_i64().unwrap()).abs() < 5);
    let key = request["id"].as_str().unwrap();
    assert_eq!(
        fake.last("POST /api/articles"),
        json!({ "article": {
            "title": format!("piggy-{key}"), "published": false,
            "body_markdown": "**Look**\nhere\n\n![A \\[big\\] loaf \"<1 kg\"](https://dev-to-uploads.example/2.png)\n\n![](https://dev-to-uploads.example/3.png)",
            "tags": ["bread", "baking"], "main_image": "https://dev-to-uploads.example/1.png",
            "canonical_url": "https://bakery.example/bread", "description": "How we bake",
            "series": "Bakery", "ai_disclosure_level": "some_ai",
        } })
    );
    assert_eq!(
        fake.last("PUT /api/articles/101"),
        json!({ "article": { "title": "Our bread", "published": true } })
    );
    let image = "POST /api/images";
    assert_eq!(
        fake.take(),
        [
            image,
            image,
            image,
            "GET /api/articles/me/all",
            "POST /api/articles",
            "PUT /api/articles/101",
        ]
    );
}

#[tokio::test]
async fn a_post_goes_to_a_site_with_everything() {
    let setup = WordPress.setup().await;
    let fake = &setup.fake;
    let (post, request) = with_images(&setup).await;
    let settings = json!({
        "title": "Our bread", "excerpt": "How we bake", "categories": [4], "tags": ["bread", "Baking"],
    });
    setup.article_with(request.clone(), settings).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["error"], Value::Null);
    assert_eq!(delivery["url"], "https://bakery.example/blog/our-bread/");
    assert_eq!(delivery["remote_id"], "501");
    assert!((unix_now() - delivery["published_at"].as_i64().unwrap()).abs() < 5);
    let key = request["id"].as_str().unwrap();
    let figure = |id, alt_text| {
        format!(
            "<figure class=\"wp-block-image\"><img src=\"https://bakery.example/blog/files/{id}.png?a=1&amp;b=2\" alt=\"{alt_text}\" class=\"wp-image-{id}\"/></figure>\n"
        )
    };
    let sent = {
        let service = fake.service();
        let mut requests = service.requests.iter();
        requests
            .find(|request| request.name == "POST /wp/v2/posts")
            .unwrap()
            .json
            .clone()
    };
    assert_eq!(
        sent,
        json!({
            "status": "draft", "slug": format!("piggy-{key}-3"), "title": "Our bread",
            "content": format!(
                "<p><strong>Look</strong><br />\nhere</p>\n{}{}",
                figure(2, "A &#91;big]\nloaf &quot;&lt;1 kg&quot;"),
                figure(3, ""),
            ),
            "excerpt": "How we bake", "categories": [4], "tags": [1, 2], "featured_media": 1,
        })
    );
    assert_eq!(
        fake.last("POST /wp/v2/posts/501"),
        json!({ "status": "publish", "slug": "" })
    );
    {
        let service = fake.service();
        let body = String::from_utf8_lossy(&service.requests[0].body);
        assert!(body.contains("name=\"alt_text\"\r\n\r\nA loaf\r\n"));
        assert_eq!(service.wordpress.tags, ["Bread", "Baking"]);
    }
    let (file, tag) = ("POST /wp/v2/media", "POST /wp/v2/tags");
    assert_eq!(
        fake.take(),
        [
            file,
            file,
            file,
            tag,
            tag,
            "GET /wp/v2/posts",
            "POST /wp/v2/posts",
            "POST /wp/v2/posts/501",
        ]
    );
}

/// A site takes everything for HTML, and people do not write that.
#[tokio::test]
async fn what_looks_like_html_reaches_a_site_as_it_was_written() {
    let setup = WordPress.setup().await;
    let text = "An `Option<T>` & a Vec<String>\n<script>alert(1)</script>";
    let post = setup.browser().draft(text, &[&setup.channel]).await;
    let request = publish(&post, text, None, &[&setup.channel]);
    let settings =
        json!({ "title": "Option<T> & more", "excerpt": "What <T> is", "tags": ["Vec<T>", "R&D"] });
    setup.article_with(request, settings).await;
    setup.wait(&post, "published").await;
    let service = setup.fake.service();
    let page = &service.wordpress.posts[0];
    assert_eq!(page.title, "Option&lt;T&gt; &amp; more");
    assert_eq!(page.fields["excerpt"], "What &lt;T&gt; is");
    assert_eq!(
        page.content,
        "<p>An <code>Option&lt;T&gt;</code> &amp; a Vec&lt;String&gt;</p>\n<p>&lt;script&gt;alert(1)&lt;/script&gt;</p>\n"
    );
    assert_eq!(service.wordpress.tags, ["Bread", "Vec&lt;T&gt;", "R&amp;D"]);
}

/// WordPress runs what is in square brackets, everywhere in the text.
#[tokio::test]
async fn a_shortcode_reaches_a_site_as_it_was_written() {
    let setup = WordPress.setup().await;
    setup.fake.next(WordPress.publish(), Reaction::Lost);
    let text = "My talk [video] and `[gallery]`\n\n[a](https://a.example/?b[]=1 \"[c]\") [[d]]";
    let post = setup.article(WordPress, text, None).await;
    // Piggy recognizes the text again.
    assert_eq!(setup.error(&post, "published").await, Value::Null);
    let service = setup.fake.service();
    let content = &service.wordpress.posts[0].content;
    assert!(!content.contains('['), "{content}");
    assert!(content.starts_with("<p>My talk &#091;video] and <code>&#091;gallery]</code></p>"));
}

#[tokio::test]
async fn a_file_does_not_say_where_it_was_made() {
    let png = |note: &[u8]| [IMAGE_START, note, IMAGE_END].concat();
    let mut photo = Cursor::new(Vec::new());
    RgbImage::new(48, 32)
        .write_to(&mut photo, ImageFormat::WebP)
        .unwrap();
    let mut photo = photo.into_inner();
    photo.extend([b"EXIF\x1A\0\0\0", TURNED].concat());
    let length = photo.len() as u32 - 8;
    photo[4..8].copy_from_slice(&length.to_le_bytes());
    let video = |note: &[u8]| [&MP4[..24], b"\0\0\0\x18moov\0\0\0\x10", note].concat();
    let gif = [&b"GIF89a"[..], &[0; 20]].concat();
    let webm = b"\x1A\x45\xDF\xA3\x9F\x42\x86\x81\x01\x42\x82\x84webm".to_vec();
    for (file, mime, sent) in [
        (png(NOTE), "image/png", Some(png(b""))),
        // It has to be drawn again to be upright.
        (photo, "image/jpeg", None),
        (gif.clone(), "image/gif", Some(gif)),
        (
            video(b"udta+48.1351"),
            "video/mp4",
            Some(video(b"free\0\0\0\0\0\0\0\0")),
        ),
        (webm.clone(), "video/webm", Some(webm)),
    ] {
        for network in NETWORKS {
            if network == Devto && mime.starts_with("video/") {
                continue;
            }
            let setup = network.setup().await;
            let (browser, id) = (setup.browser(), id());
            upload(&browser, &id, file.clone()).await;
            let (post, request) = browser.draft_with(&id, "", &[&setup.channel]).await;
            setup.article_with(request, network.settings()).await;
            assert_eq!(setup.error(&post, "published").await, Value::Null);
            let service = setup.fake.service();
            let uploads = match network {
                Devto => &service.devto.images,
                WordPress => &service.wordpress.uploads,
            };
            let [
                FormFile {
                    name,
                    mime: sent_mime,
                    bytes,
                },
            ] = &uploads[..]
            else {
                panic!("one file");
            };
            assert_eq!(sent_mime, mime, "{network:?}");
            let extension = mime.rsplit('/').next().unwrap().replace("jpeg", "jpg");
            assert_eq!(*name, format!("{id}.{extension}"));
            match &sent {
                Some(sent) => assert!(bytes == sent, "{network:?} {mime}"),
                None => {
                    let size = imagesize::blob_size(bytes).unwrap();
                    assert_eq!((size.width, size.height), (32, 48));
                }
            }
        }
    }
}

#[tokio::test]
async fn an_image_that_is_too_large_for_devto_becomes_smaller() {
    let image = |width| {
        let mut bytes = Cursor::new(Vec::new());
        let image = RgbImage::new(width, 40);
        image.write_to(&mut bytes, ImageFormat::Png).unwrap();
        bytes.into_inner()
    };
    for (network, width, sent) in [
        (Devto, 4_096, 4_096),
        (Devto, 4_097, 4_000),
        (WordPress, 5_000, 5_000),
    ] {
        let setup = network.setup().await;
        let (browser, id) = (setup.browser(), id());
        upload(&browser, &id, image(width)).await;
        let (post, request) = browser.draft_with(&id, "", &[&setup.channel]).await;
        setup.article_with(request, network.settings()).await;
        assert_eq!(setup.error(&post, "published").await, Value::Null);
        let service = setup.fake.service();
        let file = match network {
            Devto => &service.devto.images[0],
            WordPress => &service.wordpress.uploads[0],
        };
        assert_eq!(imagesize::blob_size(&file.bytes).unwrap().width, sent);
    }

    let setup = Devto.setup().await;
    let (browser, id) = (setup.browser(), id());
    let mut animation = image(4_097);
    let frames = b"\0\0\0\x08acTL\0\0\0\x02\0\0\0\0\0\0\0\0";
    animation.splice(33..33, *frames);
    upload(&browser, &id, animation).await;
    let (post, request) = browser.draft_with(&id, "", &[&setup.channel]).await;
    setup.article_with(request, Devto.settings()).await;
    assert_eq!(
        setup.error(&post, "failed").await,
        "An animated image of this post has too many pixels for Dev.to, and Piggy would make a still picture of it. Make it smaller yourself, and replace it."
    );
}

#[tokio::test]
async fn a_video_is_never_the_cover_of_a_post() {
    let setup = WordPress.setup().await;
    let browser = setup.browser();
    let video = id();
    upload(&browser, &video, &b"\0\0\0\x18ftypmp42\0\0\0\0mp42isom"[..]).await;
    let (post, request) = browser.draft_with(&video, "", &[&setup.channel]).await;
    setup.article_with(request, WordPress.settings()).await;
    setup.wait(&post, "published").await;
    let service = setup.fake.service();
    let page = &service.wordpress.posts[0];
    assert_eq!(page.cover, 0);
    assert_eq!(
        page.content,
        "<p>Look</p>\n<figure class=\"wp-block-video\"><video controls src=\"https://bakery.example/blog/files/1.png?a=1&amp;b=2\"></video></figure>\n"
    );
}

#[tokio::test]
async fn a_post_for_later_goes_out_when_it_is_due() {
    for network in NETWORKS {
        let setup = network.setup().await;
        let at = unix_now() + 2;
        let post = setup.article(network, "Fresh bread", Some(at)).await;
        let other = setup.article(network, "Fresh cake", later()).await;
        setup.wait(&post, "pending").await;
        // Not even a draft.
        assert_eq!(setup.fake.take(), [""; 0]);
        let delivery = setup.wait(&post, "published").await;
        assert!(delivery["published_at"].as_i64().unwrap() >= at);
        setup.wait(&other, "pending").await;
        assert_eq!(network.published(&setup.fake), ["Our bread"]);
    }
}

#[tokio::test]
async fn an_article_that_arrived_without_an_answer_is_found_by_its_id() {
    for network in NETWORKS {
        let setup = network.setup().await;
        // Something that looks the same does not matter.
        network.add(&setup.fake, "Our bread", "Fresh bread");
        let publish = match network {
            Devto => "PUT /api/articles/102",
            WordPress => "POST /wp/v2/posts/502",
        };
        setup.fake.next(publish, Reaction::Lost);
        let post = setup.article(network, "Fresh bread 🍞", None).await;
        let delivery = setup.wait(&post, "published").await;
        assert_eq!(delivery["error"], Value::Null, "{network:?}");
        let id = publish.rsplit('/').next().unwrap();
        assert_eq!(delivery["remote_id"], id);
        assert!(delivery["url"].as_str().unwrap().starts_with("https://"));
        assert_eq!(setup.fake.count(publish), 1);
        assert_eq!(network.published(&setup.fake).len(), 2);
    }
}

#[tokio::test]
async fn a_title_that_devto_changes_belongs_to_the_same_article() {
    let setup = Devto.setup().await;
    setup.fake.next(Devto.publish(), Reaction::Lost);
    let post = setup.browser().draft("Bread", &[&setup.channel]).await;
    let request = publish(&post, "Bread", None, &[&setup.channel]);
    let settings = json!({ "title": "Flour → bread", "ai_disclosure_level": "no_ai" });
    setup.article_with(request, settings).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["error"], Value::Null);
    assert_eq!(Devto.published(&setup.fake), ["Flour bread"]);
}

/// Nothing but an error of the API says that an article is not online, and nothing but the right answer that it is.
#[tokio::test]
async fn an_article_that_did_not_arrive_is_still_a_draft() {
    for network in NETWORKS {
        let not_there = format!(
            "The post is not on {}, so it was not published. You can publish it again.",
            network.name()
        );
        let page = Page {
            status: "future".into(),
            ..Page::new(501, "Our bread", "")
        };
        let odd = match network {
            Devto => vec![
                json!({ "id": 7, "slug": "a", "url": "https://dev.to/a", "published_at": to_iso(unix_now()) }),
                json!({ "id": 101, "slug": "a", "url": "https://dev.to/a", "published_at": null }),
                json!({ "id": 101, "slug": "a", "url": "https://dev.to/a", "published_at": to_iso(unix_now() + 3600) }),
                json!({ "id": 101, "slug": "a-temp-slug-1", "url": null, "published_at": to_iso(unix_now()) }),
            ],
            WordPress => vec![
                json!({ "id": 7, "status": "publish", "link": "https://bakery.example/a" }),
                json!({ "id": 501, "status": page.status, "link": "https://bakery.example/a" }),
                json!({ "id": 501, "link": "https://bakery.example/a" }),
            ],
        };
        let odd = odd.into_iter().map(|answer| (200, answer));
        let strange = [
            (200, json!("<html>")),
            (200, json!({ "error": "No", "status": 422 })),
            (400, json!("<html>")),
            (401, json!({})),
            (403, json!("<html>Blocked</html>")),
            (404, json!({ "message": "No such page" })),
            // Another status than that of the answer.
            (422, json!({ "error": "No", "status": 200 })),
            (400, wordpress::problem_json(200, "rest_some_error", "No")),
            (500, json!({ "error": "No", "status": 500 })),
            (503, json!({})),
        ];
        for (status, answer) in odd.chain(strange) {
            let setup = network.setup().await;
            let reaction = Reaction::Answer(status, &[], answer.clone());
            setup.fake.next(network.publish(), reaction);
            let (go_on, ready) = oneshot::channel();
            setup.fake.next("GET /", works());
            setup.fake.next("GET /", Reaction::Wait(ready));
            let post = setup.article(network, "Fresh bread", None).await;
            let delivery = setup.wait(&post, "unknown").await;
            let reason = delivery["error"].as_str().unwrap();
            assert!(
                reason.ends_with("so Piggy is going to look for it."),
                "{reason}"
            );
            go_on.send(None).unwrap();
            assert_eq!(setup.error(&post, "failed").await, not_there, "{answer}");
            assert_eq!(network.published(&setup.fake), [""; 0]);

            // The same draft becomes the article.
            setup
                .article_again(network, &post, "Fresh bread", None)
                .await;
            let delivery = setup.wait(&post, "published").await;
            assert_eq!(delivery["remote_id"], network.first_id());
            assert_eq!(network.count(&setup.fake), 1);
        }
    }
}

#[tokio::test]
async fn a_draft_whose_answer_gets_lost_is_used_again() {
    for network in NETWORKS {
        let setup = network.setup().await;
        setup.fake.next(network.draft(), Reaction::Lost);
        let post = setup.article(network, "Fresh bread", None).await;
        let delivery = setup.wait(&post, "published").await;
        assert_eq!(delivery["remote_id"], network.first_id());
        assert_eq!(network.count(&setup.fake), 1);
        assert_eq!(network.published(&setup.fake), ["Our bread"]);
    }
}

/// Piggy first finds the draft by its mark. The user can publish it before or during the next change.
#[tokio::test]
async fn a_draft_whose_answer_gets_lost_is_not_published_twice() {
    for network in NETWORKS {
        for before in [true, false] {
            let setup = network.setup().await;
            let fake = &setup.fake;
            fake.next(network.draft(), Reaction::Lost);
            let (go_on, ready) = oneshot::channel();
            if before {
                fake.next("GET /", works());
                fake.next("GET /", Reaction::Wait(ready));
            } else {
                fake.next(network.publish(), Reaction::Wait(ready));
            }
            let post = setup.article(network, "Fresh bread", None).await;
            if before {
                setup
                    .browser()
                    .wait_until(&post, &setup.channel, |delivery| {
                        delivery["check_at"].is_number()
                    })
                    .await;
            } else {
                fake.until(network.publish()).await;
                // There is no time for another try, but Piggy can still look for the article.
                setup
                    .server
                    .sql("UPDATE delivery SET requested_at = unixepoch() - 16 * 60 RETURNING 1")
                    .await;
            }
            // Until Piggy sees the id, the title is its only way of recognizing this article on Dev.to.
            let has_mark = before && network == Devto;
            if has_mark {
                fake.service().devto.articles[0].published_at = Some(unix_now());
            } else {
                network.publish_by_hand(fake);
                if network == WordPress && !before {
                    fake.service().wordpress.posts[0].slug = "our-bread".into();
                }
            }
            go_on.send(None).unwrap();
            let delivery = setup.browser().outcome(&post, &setup.channel).await;
            assert_eq!(network.count(fake), 1, "{network:?} {before}");
            assert_eq!(network.published(fake).len(), 1);
            assert_eq!(fake.count(network.publish()), usize::from(!before));
            if has_mark {
                assert_eq!(delivery["state"], "unknown", "{delivery}");
                assert_eq!(delivery["draft"]["id"], network.first_id());
            } else {
                assert_eq!(delivery["state"], "published", "{delivery}");
                assert_eq!(delivery["remote_id"], network.first_id());
            }
        }
    }
}

/// An article taken back on Dev.to still has the time and slug of its first publication.
#[tokio::test]
async fn a_retry_can_publish_an_article_that_the_user_took_back_on_devto() {
    let setup = Devto.setup().await;
    let fake = &setup.fake;
    fake.next(Devto.publish(), Devto.error(422, "No"));
    let post = setup.article(Devto, "Fresh bread", None).await;
    setup.wait(&post, "failed").await;
    Devto.publish_by_hand(fake);
    fake.service().devto.articles[0].unpublished = true;
    fake.take();
    setup
        .article_changed(Devto, &post, ["Fresh bread", "Fresh cake"], None)
        .await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["remote_id"], Devto.first_id());
    assert_eq!(fake.count(Devto.publish()), 2);
    assert_eq!(fake.service().devto.articles[0].body, "Fresh cake");
    assert_eq!(Devto.published(fake), ["Our bread"]);
}

#[tokio::test]
async fn a_retry_changes_the_draft_of_the_first_try() {
    for network in NETWORKS {
        let setup = network.setup().await;
        let browser = setup.browser();
        let refusal = network.error(422, "Title is too &quot;good&quot;");
        setup.fake.next(network.publish(), refusal);
        let settings = match network {
            Devto => json!({
                "title": "Our bread", "ai_disclosure_level": "no_ai", "tags": ["bread"], "series": "Bakery",
            }),
            WordPress => json!({ "title": "Our bread", "categories": [4], "excerpt": "Bread" }),
        };
        let post = browser.draft("Fresh bread", &[&setup.channel]).await;
        let request = publish(&post, "Fresh bread", None, &[&setup.channel]);
        setup.article_with(request, settings).await;
        let reason = match network {
            Devto => "Dev.to refused this: Title is too &quot;good&quot;",
            WordPress => "WordPress refused this: Title is too \"good\"",
        };
        assert_eq!(setup.error(&post, "failed").await, reason);
        assert_eq!(network.published(&setup.fake), [""; 0]);

        let nothing = json!({ "tags": null, "series": null, "categories": null, "excerpt": null });
        browser
            .push(with_id(json!({
                "type": "save_settings", "post": post, "channel": setup.channel, "settings": nothing,
            })))
            .await;
        setup
            .article_changed(network, &post, ["Fresh bread", "Fresh cake"], None)
            .await;
        let delivery = setup.wait(&post, "published").await;
        assert_eq!(delivery["remote_id"], network.first_id());
        assert_eq!(delivery["error"], Value::Null);
        let service = setup.fake.service();
        match network {
            Devto => {
                let [article] = &service.devto.articles[..] else {
                    panic!("one article");
                };
                assert_eq!(article.body, "Fresh cake");
                let left = json!({
                    "tags": [], "main_image": null, "canonical_url": null, "description": null, "series": null,
                    "ai_disclosure_level": "no_ai",
                });
                assert_eq!(article.fields, left);
            }
            WordPress => {
                let [page] = &service.wordpress.posts[..] else {
                    panic!("one post");
                };
                assert_eq!(page.content, "<p>Fresh cake</p>\n");
                assert_eq!(page.fields, json!({ "excerpt": "", "tags": [] }));
                // The one that WordPress takes if there is no other.
                assert_eq!(page.categories, [1]);
            }
        }
    }
}

#[tokio::test]
async fn a_draft_that_the_user_deleted_is_written_again() {
    for network in NETWORKS {
        for is_in_trash in [false, true] {
            let setup = network.setup().await;
            setup.fake.next(network.publish(), network.error(422, "No"));
            let post = setup.article(network, "Fresh bread", None).await;
            setup.wait(&post, "failed").await;
            if !is_in_trash {
                network.forget_all(&setup.fake);
            } else if network == WordPress {
                setup.fake.service().wordpress.posts[0].status = "trash".into();
            } else {
                continue;
            }
            setup.fake.take();
            let texts = ["Fresh bread", "Fresh cake"];
            setup.article_changed(network, &post, texts, None).await;
            setup.wait(&post, "published").await;
            assert_eq!(network.published(&setup.fake), ["Our bread"]);
            if is_in_trash {
                assert_eq!(setup.fake.count(network.publish()), 0);
                let service = setup.fake.service();
                assert_eq!(service.wordpress.posts[0].content, "<p>Fresh bread</p>\n");
            }
        }
    }
}

/// Otherwise the user would get a link that leads nowhere.
#[tokio::test]
async fn a_draft_that_is_gone_is_forgotten() {
    for network in NETWORKS {
        for has_answer in [true, false] {
            let setup = network.setup().await;
            let (go_on, ready) = oneshot::channel();
            setup.fake.next(network.publish(), Reaction::Wait(ready));
            let post = setup.article(network, "Fresh bread", None).await;
            setup.fake.until(network.publish()).await;
            network.forget_all(&setup.fake);
            let answer = Reaction::Answer(502, &[], json!("<html>"));
            go_on.send((!has_answer).then_some(answer)).unwrap();
            let delivery = setup.wait(&post, "failed").await;
            assert_eq!(delivery["draft"], Value::Null, "{network:?} {has_answer}");
            assert_eq!(
                delivery["error"],
                format!(
                    "The post is not on {}, so it was not published. You can publish it again.",
                    network.name()
                )
            );
            setup
                .article_again(network, &post, "Fresh bread", None)
                .await;
            assert_eq!(setup.error(&post, "published").await, Value::Null);
            assert_eq!(network.count(&setup.fake), 1);
        }
    }
}

/// The user deleted the first draft, and the retry made another one. The backup only knows the first one.
#[tokio::test]
async fn an_article_from_another_draft_is_found_after_a_backup_is_restored() {
    let texts = ["Fresh bread", "Fresh **cake**"];
    for network in NETWORKS {
        let setup = network.setup().await;
        setup.fake.next(network.publish(), network.error(422, "No"));
        let post = setup.article(network, texts[0], None).await;
        setup.wait(&post, "failed").await;
        network.forget_all(&setup.fake);
        // The next draft gets another id.
        network.add(&setup.fake, "Other", "Something else");
        let at = Some(unix_now() + 2);
        setup.article_changed(network, &post, texts, at).await;
        setup.wait(&post, "pending").await;
        let backup = setup.server.back_up().await;
        let published = setup.wait(&post, "published").await;
        assert_ne!(published["remote_id"], network.first_id());

        let setup = setup.crash().await.restore(backup);
        let browser = setup.browser();
        let delivery = browser.outcome(&post, &setup.channel).await;
        assert_eq!(network.published(&setup.fake), ["Other", "Our bread"]);
        assert_eq!(delivery["state"], "published", "{delivery}");
        assert_eq!(delivery["remote_id"], published["remote_id"]);
        assert_eq!(delivery["content"], published["content"]);
        assert_eq!(delivery["draft"], Value::Null);
    }
}

/// Editors see the drafts of others, and one request to publish can be for several accounts.
#[tokio::test]
async fn two_users_of_a_site_never_share_a_draft() {
    let setup = WordPress.setup().await;
    let browser = setup.browser();
    let mut form = site(&setup.fake, OTHER_PASSWORD);
    form["username"] = "baker".into();
    let other = browser.connect_article(&setup.fake, form).await;
    let channels = [&*setup.channel, &*other];
    let post = browser.draft("Fresh bread", &channels).await;
    let mut request = publish(&post, "Fresh bread", later(), &channels);
    for (index, title) in ["Bread of the bakery", "Bread of the baker"]
        .iter()
        .enumerate()
    {
        let settings = json!({ "title": title });
        browser
            .push(with_id(json!({
                "type": "save_settings", "post": post, "channel": channels[index], "settings": settings,
            })))
            .await;
        request["deliveries"][index]["settings"] = settings;
    }
    assert_eq!(browser.push(request).await.0, Value::Null);
    let is_due = "UPDATE delivery SET due_at = unixepoch(), check_at = unixepoch()";
    let refusal = WordPress.error(403, "No");
    setup.fake.next(WordPress.publish(), refusal);
    for (channel, state) in [(channels[0], "failed"), (channels[1], "published")] {
        let sql = format!("{is_due} WHERE channel_id = '{channel}' RETURNING 1");
        setup.server.sql(&sql).await;
        setup.server.app.publisher.wake();
        browser.wait(&post, channel, state).await;
    }
    let service = setup.fake.service();
    let posts = service.wordpress.posts.iter();
    let posts: Vec<_> = posts
        .map(|page| (page.author, &*page.title, &*page.status))
        .collect();
    assert_eq!(
        posts,
        [
            (3, "Bread of the bakery", "draft"),
            (5, "Bread of the baker", "publish"),
        ]
    );
}

/// The user can also publish the draft that Piggy left at the network. Then Piggy shows what is in that one.
#[tokio::test]
async fn a_draft_that_the_user_published_is_not_published_again() {
    let texts = ["Fresh bread", "Fresh cake"];
    for network in NETWORKS {
        for (text, at) in [(texts[0], None), (texts[1], None), (texts[1], later())] {
            let setup = network.setup().await;
            setup.fake.next(network.publish(), network.error(422, "No"));
            let post = setup.article(network, texts[0], None).await;
            setup.wait(&post, "failed").await;
            network.publish_by_hand(&setup.fake);
            setup.fake.take();
            setup
                .article_changed(network, &post, [texts[0], text], at)
                .await;
            if at.is_some() {
                setup.wait(&post, "pending").await;
                setup.make_due().await;
            }
            let delivery = setup.wait(&post, "published").await;
            assert_eq!(delivery["remote_id"], network.first_id());
            assert_eq!(delivery["content"]["segments"][0]["text"], texts[0]);
            assert_eq!(
                delivery["error"],
                format!(
                    "The post had arrived at {} the first time, so it was not sent again.",
                    network.name()
                )
            );
            assert_eq!(setup.fake.count("P"), 0);
        }
    }
}

/// The first look found a draft, but somebody published it while Piggy was preparing the retry.
#[tokio::test]
async fn a_retry_does_not_change_an_article_published_during_an_upload() {
    for (network, upload) in [
        (Devto, "POST /api/images"),
        (WordPress, "POST /wp/v2/media"),
    ] {
        let setup = network.setup().await;
        let fake = &setup.fake;
        fake.next(network.publish(), network.error(422, "No"));
        let (post, request) = with_images(&setup).await;
        setup
            .article_with(request.clone(), network.settings())
            .await;
        setup.wait(&post, "failed").await;
        // The files are too old to use again.
        setup
            .server
            .sql("UPDATE remote_media SET uploaded_at = 0 RETURNING 1")
            .await;
        fake.take();
        let (go_on, ready) = oneshot::channel();
        fake.next(upload, Reaction::Wait(ready));
        let mut settings = network.settings();
        settings["title"] = "Our cake".into();
        setup.article_with(with_id(request), settings).await;
        fake.until(upload).await;
        network.publish_by_hand(fake);
        go_on.send(None).unwrap();
        let delivery = setup.wait(&post, "published").await;
        assert_eq!(fake.count(network.publish()), 0, "{network:?}");
        assert_eq!(network.count(fake), 1);
        assert_eq!(network.published(fake), ["Our bread"]);
        assert_eq!(delivery["content"]["settings"]["title"], "Our bread");
    }
}

/// The answer to the change can be the first sign that the article is no longer a draft.
#[tokio::test]
async fn a_retry_stops_if_the_network_returns_something_other_than_a_draft() {
    for network in NETWORKS {
        let setup = network.setup().await;
        let fake = &setup.fake;
        fake.next(network.publish(), network.error(422, "No"));
        let post = setup.article(network, "Fresh bread", None).await;
        setup.wait(&post, "failed").await;
        fake.take();
        let (go_on, ready) = oneshot::channel();
        fake.next(network.publish(), Reaction::Wait(ready));
        setup
            .article_again(network, &post, "Fresh bread", None)
            .await;
        fake.until(network.publish()).await;
        let reason = network.change_by_hand(fake);
        go_on.send(None).unwrap();
        let delivery = setup.browser().outcome(&post, &setup.channel).await;
        assert_eq!(delivery["state"], "unknown", "{delivery}");
        let error = delivery["error"].as_str().unwrap();
        assert!(error.starts_with(reason), "{error}");
        assert_eq!(fake.count(network.publish()), 1);
        assert!(network.published(fake).is_empty());
    }
}

/// Dev.to lists only the newest ones, and the time of an article says nothing about the time of the retry.
#[tokio::test]
async fn an_article_behind_many_newer_ones_is_not_published_again() {
    let setup = Devto.setup().await;
    setup.fake.next(Devto.publish(), Devto.error(422, "No"));
    let post = setup.article(Devto, "Fresh bread", None).await;
    setup.wait(&post, "failed").await;
    Devto.publish_by_hand(&setup.fake);
    let days_ago = |days: i64| Some(unix_now() - days * 24 * 60 * 60);
    let newer = (0..300).map(|n: i64| Article {
        published_at: days_ago(2 + n),
        ..Article::new(900 + n as u64, "Other", "Something else")
    });
    setup.fake.service().devto.articles[0].published_at = days_ago(400);
    setup.fake.service().devto.articles.extend(newer);
    setup.fake.take();
    setup.article_again(Devto, &post, "Fresh bread", None).await;
    let delivery = setup.browser().outcome(&post, &setup.channel).await;
    assert_eq!(delivery["state"], "unknown", "{delivery}");
    assert_eq!(
        delivery["error"],
        "Dev.to has so many articles that Piggy cannot tell whether this one is there. Look on Dev.to, and then say here what you found."
    );
    assert_eq!(setup.fake.count("P"), 0);
}

/// Piggy cannot mix up the two, because it looks for an id.
#[tokio::test]
async fn a_retry_of_an_article_does_not_wait_for_another_one() {
    for network in NETWORKS {
        let setup = network.setup().await;
        setup.fake.next(network.publish(), network.error(422, "No"));
        let post = setup.article(network, "Fresh bread", None).await;
        setup.wait(&post, "failed").await;
        let publish = match network {
            Devto => "PUT /api/articles/102",
            WordPress => "POST /wp/v2/posts/502",
        };
        let (go_on, ready) = oneshot::channel();
        setup.fake.next(publish, Reaction::Wait(ready));
        let other = setup.article(network, "Fresh bread", None).await;
        setup.fake.until(publish).await;
        setup
            .article_again(network, &post, "Fresh bread", None)
            .await;
        assert_eq!(setup.error(&post, "published").await, Value::Null);
        setup.wait(&other, "submitting").await;
        go_on.send(None).unwrap();
        setup.wait(&other, "published").await;
    }
}

/// Some drafts are changed already when something else goes wrong, and some are not.
#[tokio::test]
async fn a_draft_that_the_user_published_between_two_tries_shows_what_is_in_it() {
    let texts = ["Fresh bread", "Fresh cake"];
    for network in NETWORKS {
        let limited = || Reaction::Answer(429, &[("retry-after", "60")], json!("Retry later"));
        for (reactions, text) in [
            (vec![("GET /", limited())], texts[0]),
            // The first change works.
            (
                vec![(network.publish(), works()), (network.publish(), limited())],
                texts[1],
            ),
            // Piggy does not know that it did.
            (vec![(network.publish(), Reaction::Lost)], texts[1]),
        ] {
            let setup = network.setup().await;
            setup.fake.next(network.publish(), network.error(422, "No"));
            let post = setup.article(network, texts[0], None).await;
            setup.wait(&post, "failed").await;
            for (request, reaction) in reactions {
                setup.fake.next(request, reaction);
            }
            setup.article_changed(network, &post, texts, None).await;
            let waits =
                |delivery: &Value| delivery["state"] == "pending" && !delivery["error"].is_null();
            let browser = setup.browser();
            browser.wait_until(&post, &setup.channel, waits).await;
            network.publish_by_hand(&setup.fake);
            setup.make_due().await;
            let delivery = setup.wait(&post, "published").await;
            assert_eq!(
                delivery["content"]["segments"][0]["text"], text,
                "{network:?}"
            );
            assert_eq!(network.count(&setup.fake), 1);
        }
    }
}

/// A backup does not know that the draft became another version.
#[tokio::test]
async fn piggy_knows_which_version_of_an_article_is_online() {
    let plain = "Fresh bread";
    let linked = "[Fresh bread](https://bakery.example/menu?day=1&loaf=2)";
    let changed = "[Fresh bread](https://bakery.example/menu?day=2&loaf=2)";
    for network in NETWORKS {
        for (old, middle, text, is_wanted) in [
            (linked, plain, plain, None),
            // The label alone cannot tell these versions apart after WordPress renders the Markdown.
            (plain, linked, linked, None),
            (plain, linked, changed, Some(true)),
            (plain, linked, changed, Some(false)),
            // The HTML that WordPress stores for plain text can itself be literal Markdown input.
            (linked, plain, "<p>Fresh bread</p>", Some(true)),
        ] {
            let setup = network.setup().await;
            setup.fake.next(network.publish(), network.error(422, "No"));
            let post = setup.article(network, old, None).await;
            setup.wait(&post, "failed").await;
            let backup = setup.server.back_up().await;
            setup
                .article_changed(network, &post, [old, middle], None)
                .await;
            setup.wait(&post, "published").await;

            let setup = setup.crash().await.restore(backup);
            setup.fake.take();
            setup
                .article_changed(network, &post, [old, text], None)
                .await;
            let (browser, channel) = (setup.browser(), &setup.channel);
            let delivery = browser.outcome(&post, channel).await;
            assert_eq!(setup.fake.count("P"), 0);
            assert_eq!(setup.fake.count("GET"), 1);
            let Some(is_wanted) = is_wanted else {
                assert_eq!(delivery["state"], "published", "{delivery}");
                assert_eq!(delivery["content"]["segments"][0]["text"], middle);
                assert_eq!(delivery["doubt"], Value::Null);
                continue;
            };
            assert_eq!(delivery["state"], "unknown", "{delivery}");
            assert_eq!(
                delivery["error"],
                format!(
                    "{} has another version of this article. Its title, its text or its files are not the ones that you see here. If you want this one instead, delete the other one there first. Then say here what you found.",
                    network.name()
                )
            );
            let url = match network {
                Devto => "https://dev.to/bakery/article-101",
                WordPress => "https://bakery.example/blog/our-bread/",
            };
            assert_eq!(delivery["url"], url);

            if !is_wanted {
                network.forget_all(&setup.fake);
            }
            browser.resolve(&post, channel, is_wanted).await;
            if is_wanted {
                assert_eq!(
                    setup.error(&post, "published").await,
                    "Another version of this post is online, and not the one that you see here."
                );
                assert_eq!(setup.wait(&post, "published").await["url"], url);
            } else {
                setup.wait(&post, "failed").await;
                setup.article_again(network, &post, text, None).await;
                assert_eq!(setup.error(&post, "published").await, Value::Null);
                assert_eq!(network.count(&setup.fake), 1);
            }
        }
    }
}

/// Only a browser knows that there was a retry with another text. Nobody knows whether that is in the draft.
#[tokio::test]
async fn a_browser_that_brings_back_a_retry_shows_the_version_that_is_online() {
    let texts = ["Fresh bread", "Fresh cake"];
    for network in NETWORKS {
        for (is_changed, has_answer) in [(false, true), (true, true), (false, false)] {
            let setup = network.setup().await;
            setup.fake.next(network.publish(), network.error(422, "No"));
            let post = setup.article(network, texts[0], None).await;
            setup.wait(&post, "failed").await;
            let backup = setup.server.back_up().await;
            let at = has_answer.then(|| unix_now() + 2);
            let mut request = publish(&post, texts[1], at, &[&setup.channel]);
            let change = save(
                &post,
                &[segment(&post, texts[0])],
                &[segment(&post, texts[1])],
            );
            setup.browser().push(change).await;
            if !is_changed && !has_answer {
                network.publish_by_hand(&setup.fake);
            }
            setup
                .article_with(request.clone(), network.settings())
                .await;
            let known = setup
                .browser()
                .delivery(&post, &setup.channel)
                .await
                .unwrap();
            let (id, _) = setup.browser().rows("delivery").await.pop().unwrap();
            if !is_changed && has_answer {
                network.publish_by_hand(&setup.fake);
            }
            let sent = setup.wait(&post, "published").await;

            let setup = setup.crash().await.restore(backup);
            setup.fake.take();
            let browser = setup.browser();
            if has_answer {
                browser.restore(&id, known, 0).await;
            } else {
                // The browser sends the request again, and that is too late to publish anything.
                request["resent"] = true.into();
                let requested_at = request["requested_at"].as_i64().unwrap();
                request["requested_at"] = (requested_at - 20 * 60 * 1000).into();
                setup.article_with(request, network.settings()).await;
            }
            let delivery = browser.outcome(&post, &setup.channel).await;
            assert_eq!(delivery["state"], "published", "{delivery}");
            let text = texts[usize::from(is_changed)];
            assert_eq!(delivery["content"]["segments"][0]["text"], text);
            assert_eq!(delivery["error"], sent["error"]);
            assert_eq!(delivery["doubt"], Value::Null);
            assert_eq!(setup.fake.count("P"), 0);
        }
    }
}

/// Piggy looks for an attempt that a browser remembers. The draft at the network belongs to another one.
#[tokio::test]
async fn the_draft_of_another_attempt_says_nothing_about_this_one() {
    for network in NETWORKS {
        let setup = network.setup().await;
        setup.fake.next(network.publish(), network.error(422, "No"));
        let post = setup.article(network, "Fresh bread", None).await;
        setup.wait(&post, "failed").await;
        setup
            .article_again(network, &post, "Fresh bread", later())
            .await;
        // This could be the one that Piggy looks for.
        network.add(&setup.fake, "Our bread", "Fresh rolls!");
        let mut request = publish(&post, "Fresh rolls", None, &[&setup.channel]);
        request["deliveries"][0]["settings"] = network.settings();
        let browser = setup.browser();
        browser.restore(&id(), sent(&request, -60), 0).await;
        let error = "a post with this text or at this time";
        for _ in 0..2 {
            let delivery = browser.outcome(&post, &setup.channel).await;
            assert_eq!(delivery["state"], "unknown", "{delivery}");
            let text = &delivery["content"]["segments"][0]["text"];
            assert_eq!(text, "Fresh rolls");
            let reason = delivery["error"].as_str().unwrap();
            assert!(reason.contains(error), "{reason}");
            network.publish_by_hand(&setup.fake);
            browser.check().await;
        }
    }
}

/// The user can take a post back while Piggy still prepares it, and then publish the draft at the network.
#[tokio::test]
async fn a_post_that_was_taken_back_changes_nothing_any_more() {
    let (image, file, tag) = ("POST /api/images", "POST /wp/v2/media", "POST /wp/v2/tags");
    // A retry has a draft already.
    for (network, waits_at, is_retry, tags) in [
        (Devto, image, false, vec!["rye"]),
        (Devto, "GET /", true, vec!["rye"]),
        (WordPress, file, false, vec!["rye"]),
        (WordPress, tag, false, vec!["rye"]),
        (WordPress, "GET /", true, vec!["rye"]),
        (WordPress, tag, true, vec!["rye"]),
        (WordPress, tag, true, vec!["rye", "flour"]),
    ] {
        let setup = network.setup().await;
        let (post, request) = with_images(&setup).await;
        if is_retry {
            setup.fake.next(network.publish(), network.error(422, "No"));
            setup
                .article_with(request.clone(), network.settings())
                .await;
            setup.wait(&post, "failed").await;
            setup.fake.take();
        }
        let (go_on, ready) = oneshot::channel();
        setup.fake.next(waits_at, Reaction::Wait(ready));
        let mut settings = network.settings();
        settings["title"] = "Another title".into();
        settings["tags"] = json!(tags);
        setup.article_with(with_id(request), settings).await;
        setup.fake.until(waits_at).await;
        let browser = setup.browser();
        let error = browser.unschedule(&post, &setup.channel).await;
        assert_eq!(error, Value::Null);
        if is_retry {
            network.publish_by_hand(&setup.fake);
        }
        setup.fake.take();
        go_on.send(None).unwrap();
        nothing_but_another_article_goes_out(network, &setup).await;
        setup.wait(&post, "canceled").await;
        let count = 1 + usize::from(is_retry);
        assert_eq!(network.published(&setup.fake), vec!["Our bread"; count]);
    }
}

async fn nothing_but_another_article_goes_out(network: Network, setup: &Setup) {
    let other = setup.article(network, "Other", None).await;
    setup.wait(&other, "published").await;
    let mut changes = setup.fake.take();
    changes.retain(|request| !request.starts_with("GET"));
    assert_eq!(changes.len(), 2, "{network:?}: {changes:?}");
    assert_eq!(changes[0], network.draft());
}

/// Dev.to makes Piggy wait before each change.
#[tokio::test]
async fn a_post_can_be_taken_back_right_before_the_draft_changes() {
    let pause = |options: &mut services::Options| options.devto_pause = Duration::from_millis(300);
    let connect = async |browser: &Browser<'_>, fake: &Fake| browser.connect_devto(fake, KEY).await;
    let setup = Setup::connect(pause, connect).await;
    setup.fake.next(Devto.publish(), Devto.error(422, "No"));
    let post = setup.article(Devto, "Fresh bread", None).await;
    setup.wait(&post, "failed").await;
    setup.fake.take();
    let texts = ["Fresh bread", "Fresh cake"];
    setup.article_changed(Devto, &post, texts, None).await;
    setup.fake.until("GET /").await;
    setup.browser().unschedule(&post, &setup.channel).await;
    Devto.publish_by_hand(&setup.fake);
    nothing_but_another_article_goes_out(Devto, &setup).await;
    assert_eq!(setup.fake.service().devto.articles[0].body, "Fresh bread");
}

/// Getting a photo ready can take seconds, and Dev.to makes Piggy wait after that. Nobody can delete a file there.
#[tokio::test]
async fn a_post_can_be_taken_back_right_before_an_image_is_uploaded() {
    let pause = |options: &mut services::Options| options.devto_pause = Duration::from_millis(300);
    for network in NETWORKS {
        let setup = network.setup_with(pause).await;
        let (post, request) = with_images(&setup).await;
        let drawing = &setup.server.app.services.drawing;
        let other_photo = drawing.lock().await;
        setup.article_with(request, network.settings()).await;
        // Until Piggy waits for the other photo.
        while Arc::strong_count(drawing) == 1 {
            tokio::task::yield_now().await;
        }
        let browser = setup.browser();
        if network == Devto {
            drop(other_photo);
            // The photo is ready long before the pause ends.
            tokio::time::sleep(Duration::from_millis(100)).await;
            browser.unschedule(&post, &setup.channel).await;
        } else {
            browser.unschedule(&post, &setup.channel).await;
            drop(other_photo);
        }
        nothing_but_another_article_goes_out(network, &setup).await;
        setup.wait(&post, "canceled").await;
    }
}

/// Whatever happens in the meantime, the next try uses the draft that is there.
#[tokio::test]
async fn a_draft_of_a_post_that_was_taken_back_is_not_forgotten() {
    let texts = ["Fresh bread", "Fresh cake"];
    for network in NETWORKS {
        let setup = network.setup().await;
        let (go_on, ready) = oneshot::channel();
        setup.fake.next(network.draft(), Reaction::Wait(ready));
        let post = setup.article(network, texts[0], None).await;
        setup.fake.until(network.draft()).await;
        let browser = setup.browser();
        browser.unschedule(&post, &setup.channel).await;
        go_on.send(None).unwrap();
        let has_draft = |delivery: &Value| !delivery["draft"].is_null();
        let delivery = browser.wait_until(&post, &setup.channel, has_draft).await;
        assert_eq!(delivery["state"], "canceled");
        assert_eq!(delivery["draft"]["id"], network.first_id());
        let url = match network {
            Devto => "https://dev.to/bakery/article-101-temp-slug-1234567/edit",
            WordPress => "https://bakery.example/blog/wp/wp-admin/post.php?post=501&action=edit",
        };
        assert_eq!(delivery["draft"]["url"], url);
        assert_eq!(network.published(&setup.fake), [""; 0]);

        setup.article_changed(network, &post, texts, None).await;
        setup.wait(&post, "published").await;
        assert_eq!(network.count(&setup.fake), 1);
    }
}

/// The post is about another request then, and still the same article.
#[tokio::test]
async fn a_draft_of_a_post_that_gets_another_time_is_not_forgotten() {
    for network in NETWORKS {
        let setup = network.setup().await;
        let (go_on, ready) = oneshot::channel();
        setup.fake.next(network.draft(), Reaction::Wait(ready));
        let post = setup
            .article(network, "Fresh bread", Some(unix_now()))
            .await;
        setup.fake.until(network.draft()).await;
        let browser = setup.browser();
        let at = unix_now() + 3600;
        let request = browser.new_time(&post, &[&setup.channel], at).await;
        assert_eq!(browser.push(request).await.0, Value::Null);
        go_on.send(None).unwrap();
        let has_draft = |delivery: &Value| !delivery["draft"].is_null();
        let delivery = browser.wait_until(&post, &setup.channel, has_draft).await;
        assert_eq!(delivery["draft"]["id"], network.first_id());
        assert_eq!(
            (&delivery["state"], &delivery["check_at"]),
            (&json!("pending"), &json!(at))
        );
        assert_eq!(network.published(&setup.fake), [""; 0]);

        setup.make_due().await;
        setup.wait(&post, "published").await;
        assert_eq!(network.count(&setup.fake), 1);
    }
}

/// Piggy publishes nothing for a later time, so somebody else must have done that.
#[tokio::test]
async fn a_post_that_somebody_changed_there_is_left_to_the_user() {
    for network in NETWORKS {
        let setup = network.setup().await;
        setup.fake.next(network.publish(), Reaction::Lost);
        let (go_on, ready) = oneshot::channel();
        setup.fake.next("GET /", works());
        setup.fake.next("GET /", Reaction::Wait(ready));
        let post = setup.article(network, "Fresh bread", None).await;
        setup.wait(&post, "unknown").await;
        let reason = network.change_by_hand(&setup.fake);
        go_on.send(None).unwrap();
        let delivery = setup.browser().outcome(&post, &setup.channel).await;
        assert_eq!(delivery["state"], "unknown");
        let error = delivery["error"].as_str().unwrap();
        assert!(error.starts_with(reason), "{error}");
        if network == WordPress {
            let page = "https://bakery.example/blog/wp/wp-admin/post.php?post=501&action=edit";
            assert_eq!(delivery["draft"]["url"], page);
        }

        // The user knows better, so Piggy does not find the same again.
        let browser = setup.browser();
        let answer = browser.resolve(&post, &setup.channel, false).await;
        assert_eq!(answer, Value::Null);
        setup
            .article_again(network, &post, "Fresh bread", None)
            .await;
        let delivery = setup.wait(&post, "published").await;
        assert_ne!(delivery["remote_id"], network.first_id());
        assert_eq!(network.count(&setup.fake), 2);
    }
}

/// After a backup was restored, two attempts can be about the same draft. One answer is enough for both.
#[tokio::test]
async fn the_user_says_only_once_that_an_article_is_not_there() {
    let texts = ["Fresh bread", "Fresh cake"];
    for network in NETWORKS {
        let setup = network.setup().await;
        setup.fake.next(network.publish(), network.error(422, "No"));
        let post = setup.article(network, texts[0], None).await;
        setup.wait(&post, "failed").await;
        let backup = setup.server.back_up().await;
        setup.article_changed(network, &post, texts, later()).await;
        let (id, mut retry) = setup.browser().rows("delivery").await.pop().unwrap();
        // The browser does not know what became of it.
        retry["due_at"] = Value::Null;

        let setup = setup.crash().await.restore(backup);
        let reason = network.change_by_hand(&setup.fake);
        let browser = setup.browser();
        browser.restore(&id, retry, 0).await;
        let delivery = browser.outcome(&post, &setup.channel).await;
        let error = delivery["error"].as_str().unwrap();
        assert!(error.starts_with(reason), "{error}");
        assert_eq!(delivery["doubt"]["draft"]["id"], delivery["draft"]["id"]);

        browser.resolve(&post, &setup.channel, false).await;
        setup.article_changed(network, &post, texts, None).await;
        let delivery = browser.outcome(&post, &setup.channel).await;
        assert_eq!(delivery["state"], "published", "{delivery}");
        assert_ne!(delivery["remote_id"], network.first_id());
        assert_eq!(network.count(&setup.fake), 2);
    }
}

/// Everything that a plugin does comes after WordPress has published the post.
#[tokio::test]
async fn an_error_after_a_post_is_public_does_not_say_that_it_is_not() {
    for (look, state) in [
        (works(), "published"),
        (Reaction::Answer(503, &[], json!({})), "published"),
        (
            Reaction::Answer(404, &[], json!({ "message": "No" })),
            "published",
        ),
    ] {
        let setup = WordPress.setup().await;
        let (go_on, ready) = oneshot::channel();
        setup.fake.next(WordPress.publish(), Reaction::Wait(ready));
        let post = setup.article(WordPress, "Fresh bread", None).await;
        setup.fake.until(WordPress.publish()).await;
        WordPress.publish_by_hand(&setup.fake);
        setup.fake.next("GET /", look);
        go_on.send(Some(WordPress.error(400, "No"))).unwrap();
        let delivery = setup.wait(&post, state).await;
        assert_eq!(delivery["remote_id"], "501");
        assert_eq!(delivery["error"], Value::Null);
        assert_eq!(setup.fake.count(WordPress.publish()), 1);
    }
}

/// Dev.to lists them before anything else.
#[tokio::test]
async fn an_article_is_found_among_many_drafts() {
    let setup = Devto.setup().await;
    for id in 900..1050 {
        let draft = Article {
            published_at: None,
            ..Article::new(id, "Idea", "")
        };
        setup.fake.service().devto.articles.push(draft);
    }
    setup.fake.next(Devto.draft(), Reaction::Lost);
    setup.fake.next("PUT /api/articles/251", works());
    setup.fake.next("PUT /api/articles/251", Reaction::Lost);
    let post = setup.article(Devto, "Fresh bread", None).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["remote_id"], "251");
    assert_eq!(Devto.count(&setup.fake), 151);
}

#[tokio::test]
async fn a_crash_while_an_article_is_published_does_not_publish_it_twice() {
    for network in NETWORKS {
        for has_arrived in [true, false] {
            let setup = network.setup().await;
            let (go_on, ready) = oneshot::channel();
            let reaction = if has_arrived {
                Reaction::Silent
            } else {
                Reaction::Wait(ready)
            };
            setup.fake.next(network.publish(), reaction);
            let post = setup.article(network, "Fresh bread", None).await;
            setup.wait(&post, "submitting").await;
            setup.fake.until(network.publish()).await;
            while has_arrived && network.published(&setup.fake).is_empty() {
                tokio::task::yield_now().await;
            }
            let stopped = setup.crash().await;
            drop(go_on);
            stopped.fake.take();
            let setup = stopped.start();
            let state = if has_arrived { "published" } else { "failed" };
            let delivery = setup.wait(&post, state).await;
            assert_eq!(delivery["error"].is_null(), has_arrived);
            assert_eq!(setup.fake.count("P"), 0);
            assert_eq!(
                network.published(&setup.fake).len(),
                usize::from(has_arrived)
            );
        }
    }
}

/// The draft is there, and Piggy does not know its id yet.
#[tokio::test]
async fn a_crash_while_the_draft_is_written_leaves_no_second_one() {
    for network in NETWORKS {
        let setup = network.setup().await;
        setup.fake.next(network.draft(), Reaction::Silent);
        let post = setup.article(network, "Fresh bread", None).await;
        while network.count(&setup.fake) == 0 {
            tokio::task::yield_now().await;
        }
        let setup = setup.crash().await.start();
        let delivery = setup.wait(&post, "published").await;
        assert_eq!(delivery["remote_id"], network.first_id());
        assert_eq!(network.count(&setup.fake), 1);
    }
}

#[tokio::test]
async fn an_account_that_is_removed_before_the_article_is_public_publishes_nothing() {
    for network in NETWORKS {
        for (waits_at, drafts) in [("GET /", 0), (network.draft(), 1)] {
            let setup = network.setup().await;
            let (go_on, ready) = oneshot::channel();
            setup.fake.next(waits_at, Reaction::Wait(ready));
            let post = setup.article(network, "Fresh bread", None).await;
            setup.fake.until(waits_at).await;
            setup.browser().remove_account(&setup.channel).await;
            go_on.send(None).unwrap();
            assert_eq!(
                setup.error(&post, "failed").await,
                "This channel is not connected any more."
            );
            assert_eq!(network.count(&setup.fake), drafts);
            assert_eq!(network.published(&setup.fake), [""; 0]);
            assert_eq!(setup.fake.count(network.publish()), 0);
        }
    }
}

/// Piggy starts again with the new login, and uploads nothing twice.
#[tokio::test]
async fn an_account_that_is_connected_again_before_the_article_is_public_publishes_it_once() {
    for (network, image) in [
        (Devto, "POST /api/images"),
        (WordPress, "POST /wp/v2/media"),
    ] {
        for has_images in [true, false] {
            let setup = network.setup().await;
            let browser = setup.browser();
            let (post, request) = if has_images {
                with_images(&setup).await
            } else {
                let post = browser.draft("Look", &[&setup.channel]).await;
                let request = publish(&post, "Look", None, &[&setup.channel]);
                (post, request)
            };
            let waits_at = if has_images { image } else { "GET /" };
            let (go_on, ready) = oneshot::channel();
            setup.fake.next(waits_at, Reaction::Wait(ready));
            setup.article_with(request, network.settings()).await;
            setup.fake.until(waits_at).await;
            // This also forgets the requests until now.
            let channel = match network {
                Devto => browser.connect_devto(&setup.fake, NEW_KEY).await,
                WordPress => browser.connect_wordpress(&setup.fake, NEW_PASSWORD).await,
            };
            assert_eq!(channel, setup.channel);
            go_on.send(None).unwrap();
            assert_eq!(setup.error(&post, "published").await, Value::Null);
            assert_eq!(network.published(&setup.fake), ["Our bread"]);
            assert_eq!(network.count(&setup.fake), 1);
            let others = if has_images { 2 } else { 0 };
            assert_eq!(setup.fake.count(image), others);
        }
    }
}

#[tokio::test]
async fn a_rate_limit_only_delays_an_article() {
    for network in NETWORKS {
        for is_draft in [true, false] {
            let setup = network.setup().await;
            // It is not JSON.
            let limited = Reaction::Answer(429, &[("retry-after", "2")], json!("Retry later"));
            let request = if is_draft {
                network.draft()
            } else {
                network.publish()
            };
            setup.fake.next(request, limited);
            let post = setup.article(network, "Fresh bread", None).await;
            let waits = |delivery: &Value| !delivery["error"].is_null();
            let browser = setup.browser();
            let delivery = browser.wait_until(&post, &setup.channel, waits).await;
            assert_eq!(delivery["state"], "pending");
            assert_eq!(
                delivery["error"],
                format!(
                    "{} takes no more requests for now, because there were too many. Piggy tries again.",
                    network.name()
                )
            );
            setup.wait(&post, "published").await;
            assert_eq!(network.count(&setup.fake), 1);
        }
    }
}

#[tokio::test]
async fn a_login_that_stops_working_has_to_be_replaced() {
    for (network, secret) in [(Devto, "API key"), (WordPress, "application password")] {
        for request in [network.draft(), network.publish()] {
            let setup = network.setup().await;
            setup.fake.next(request, network.error(401, "Gone"));
            let post = setup.article(network, "Fresh bread", None).await;
            let name = network.name();
            assert_eq!(
                setup.error(&post, "failed").await,
                format!(
                    "{name} does not accept the {secret} any more. Replace it in the settings of Piggy."
                )
            );
            let browser = setup.browser();
            let data = browser.channel_data(&setup.channel).await;
            assert_eq!(data["state"], "reconnect");
            assert_eq!(network.published(&setup.fake), [""; 0]);
        }
    }
}

/// A backup does not have the id of the article, so only its title, text and time tell that it is there.
#[tokio::test]
async fn an_article_is_found_after_a_backup_is_restored() {
    for network in NETWORKS {
        let setup = network.setup().await;
        let (text, at) = ("Fresh **bread**\n- and _rolls_", unix_now() + 2);
        let post = setup.article(network, text, Some(at)).await;
        let backup = setup.server.back_up().await;
        setup.wait(&post, "published").await;
        network.add(&setup.fake, "Our bread", "Something else");
        let setup = setup.crash().await.restore(backup);
        let browser = setup.browser();
        let delivery = browser.outcome(&post, &setup.channel).await;
        assert_eq!(network.published(&setup.fake), ["Our bread", "Our bread"]);
        assert_eq!(delivery["state"], "published", "{delivery}");
        assert_eq!(delivery["remote_id"], network.first_id());
    }
}

/// Taking another article for this one would show the wrong link, and hide that this one is missing.
#[tokio::test]
async fn an_article_that_is_only_similar_is_not_taken_for_the_lost_one() {
    let changes = ["", "title", "text", "beginning", "cover", "image"];
    for (network, change) in NETWORKS
        .into_iter()
        .flat_map(|one| changes.map(|two| (one, two)))
    {
        let setup = network.setup().await;
        let (post, mut request) = with_images(&setup).await;
        request["at"] = (unix_now() + 2).into();
        setup.article_with(request, network.settings()).await;
        let backup = setup.server.back_up().await;
        setup.wait(&post, "published").await;
        {
            let mut service = setup.fake.service();
            let service = &mut *service;
            let (title, text) = match network {
                Devto => {
                    let article = &mut service.devto.articles[0];
                    if change == "cover" {
                        article.fields["main_image"] = Value::Null;
                    }
                    (&mut article.title, &mut article.body)
                }
                WordPress => {
                    let page = &mut service.wordpress.posts[0];
                    if change == "cover" {
                        page.cover = 0;
                    }
                    (&mut page.title, &mut page.content)
                }
            };
            match change {
                "title" => title.push('s'),
                "text" => text.push_str("\n\nMore"),
                "beginning" => text.insert_str(0, "More\n\n"),
                "image" => {
                    let image = text.rfind(if network == Devto { "![" } else { "<figure" });
                    text.truncate(image.unwrap());
                }
                _ => {}
            }
        }
        let setup = setup.crash().await.restore(backup);
        let delivery = setup.browser().outcome(&post, &setup.channel).await;
        let state = if change.is_empty() {
            "published"
        } else {
            "unknown"
        };
        assert_eq!(delivery["state"], state, "{network:?} {change}: {delivery}");
    }
}

#[tokio::test]
async fn an_upload_that_fails_says_why() {
    let large = "An image or video of this post is larger than this site takes. The web server of the site has a limit for uploads.";
    let error = |status, code, message: &str| {
        Reaction::Answer(status, &[], wordpress::problem_json(status, code, message))
    };
    let limit =
        "The uploaded file exceeds the <code>upload_max_filesize</code> directive in php.ini.";
    for (reaction, reason) in [
        (Reaction::Answer(413, &[], json!("<html>")), large),
        (
            error(400, "rest_upload_no_data", "No data supplied."),
            large,
        ),
        (
            error(500, "rest_upload_unknown_error", limit),
            "WordPress refused this: The uploaded file exceeds the upload_max_filesize directive in php.ini.",
        ),
    ] {
        let setup = WordPress.setup().await;
        setup.fake.next("POST /wp/v2/media", reaction);
        let (post, request) = with_images(&setup).await;
        setup.article_with(request, WordPress.settings()).await;
        assert_eq!(setup.error(&post, "failed").await, reason);
        assert_eq!(WordPress.count(&setup.fake), 0);
    }

    // The site has the file, and could not make smaller images of it.
    let setup = WordPress.setup().await;
    let headers = &[("x-wp-upload-attachment-id", "42")];
    let broken = Reaction::Answer(500, headers, json!("<html>"));
    setup.fake.service().wordpress.files.push(42);
    setup.fake.next("POST /wp/v2/media", broken);
    let (post, request) = with_images(&setup).await;
    setup.article_with(request, WordPress.settings()).await;
    setup.wait(&post, "published").await;
    assert_eq!(setup.fake.service().wordpress.posts[0].cover, 42);
    assert_eq!(setup.fake.count("POST /wp/v2/media"), 3);
}

/// The delivery is about the first version again if that turns out to be online.
#[tokio::test]
async fn a_file_stays_while_a_draft_or_an_earlier_attempt_has_it() {
    for column in ["draft", "doubt"] {
        let setup = WordPress.setup().await;
        // Nobody knows what became of the first try, and then Piggy only finds the draft.
        setup
            .fake
            .next(WordPress.publish(), Reaction::Answer(502, &[], json!({})));
        let (post, request) = with_images(&setup).await;
        setup
            .article_with(request.clone(), WordPress.settings())
            .await;
        setup.wait(&post, "failed").await;
        without_images(&setup, &post, &request).await;
        let browser = setup.browser();
        // While Piggy cannot look, the doubt stays.
        for _ in 0..2 {
            setup
                .fake
                .next("GET /", Reaction::Answer(503, &[], json!({})));
        }
        setup
            .article_again(WordPress, &post, "Fresh cake", later())
            .await;
        let waits = |delivery: &Value| !delivery["error"].is_null();
        browser.wait_until(&post, &setup.channel, waits).await;
        let other = if column == "draft" { "doubt" } else { "draft" };
        let sql = format!("UPDATE delivery SET {other} = NULL RETURNING {column} IS NOT NULL");
        assert_eq!(setup.server.sql(&sql).await, 1);
        for _ in 0..2 {
            browser.catch_up().await;
            setup.server.clean_up().await;
        }
        assert_eq!(browser.rows("media").await.len(), 3, "{column}");
    }
}

/// The last cleanup before the backup can have found no post with the file.
#[tokio::test]
async fn a_file_of_a_delivery_that_a_browser_brings_back_stays() {
    for is_doubt in [false, true] {
        let setup = WordPress.setup().await;
        let browser = setup.browser();
        let (post, request) = with_images(&setup).await;
        without_images(&setup, &post, &request).await;
        setup.server.clean_up().await;
        let unused = "SELECT count(*) FROM media WHERE unused_seq IS NOT NULL";
        assert_eq!(setup.server.sql(unused).await, 3);
        if is_doubt {
            setup
                .article_again(WordPress, &post, "Fresh cake", later())
                .await;
            // While Piggy cannot look, the doubt stays.
            setup
                .fake
                .next("GET /", Reaction::Answer(503, &[], json!({})));
        }
        browser.restore(&id(), sent(&request, -60), 0).await;
        let content = if is_doubt {
            let has_looked = |delivery: &Value| !delivery["error"].is_null();
            let delivery = browser.wait_until(&post, &setup.channel, has_looked).await;
            delivery["doubt"]["content"].clone()
        } else {
            browser.outcome(&post, &setup.channel).await["content"].clone()
        };
        assert_eq!(content["segments"], request["deliveries"][0]["segments"]);
        browser.catch_up().await;
        setup.server.clean_up().await;
        assert_eq!(browser.rows("media").await.len(), 3, "{is_doubt}");
        assert_eq!(setup.server.sql(unused).await, 0);
    }
}

/// Dev.to takes only a few images in an hour.
#[tokio::test]
async fn a_retry_does_not_upload_the_images_again() {
    for (network, upload) in [
        (Devto, "POST /api/images"),
        (WordPress, "POST /wp/v2/media"),
    ] {
        let setup = network.setup().await;
        setup.fake.next(network.publish(), network.error(422, "No"));
        let (post, request) = with_images(&setup).await;
        setup
            .article_with(request.clone(), network.settings())
            .await;
        setup.wait(&post, "failed").await;
        setup
            .article_with(with_id(request), network.settings())
            .await;
        setup.wait(&post, "published").await;
        assert_eq!(setup.fake.count(upload), 3);
    }
}

#[tokio::test]
async fn a_file_that_was_deleted_from_a_site_is_uploaded_again() {
    let setup = WordPress.setup().await;
    let refusal = WordPress.error(403, "No");
    setup.fake.next(WordPress.publish(), refusal);
    let (post, request) = with_images(&setup).await;
    setup
        .article_with(request.clone(), WordPress.settings())
        .await;
    setup.wait(&post, "failed").await;
    setup.fake.service().wordpress.files.retain(|id| *id == 2);
    setup.fake.take();
    setup
        .article_with(with_id(request), WordPress.settings())
        .await;
    setup.wait(&post, "published").await;
    assert_eq!(setup.fake.count("POST /wp/v2/media"), 2);
    // One question is enough for all of them.
    assert_eq!(setup.fake.count("GET /wp/v2/media"), 1);
    let service = setup.fake.service();
    let page = &service.wordpress.posts[0];
    assert_eq!(page.cover, 4);
    for (id, is_there) in [(2, true), (3, false), (5, true)] {
        let class = format!("wp-image-{id}\"");
        assert_eq!(page.content.contains(&class), is_there, "{id}");
    }
}

/// WordPress does not say that it leaves something out, so nobody would notice that it is missing.
#[tokio::test]
async fn a_cover_that_the_site_does_not_take_is_not_left_out() {
    let setup = WordPress.setup().await;
    let (go_on, ready) = oneshot::channel();
    setup.fake.next(WordPress.draft(), Reaction::Wait(ready));
    let (post, request) = with_images(&setup).await;
    setup.article_with(request, WordPress.settings()).await;
    setup.fake.until(WordPress.draft()).await;
    setup.fake.service().wordpress.files.clear();
    go_on.send(None).unwrap();
    assert_eq!(
        setup.error(&post, "failed").await,
        "The site did not take the first image as the cover of the post. Publish it again, or remove the image."
    );
    assert_eq!(WordPress.published(&setup.fake), [""; 0]);
}

#[tokio::test]
async fn a_category_that_was_deleted_is_not_left_out() {
    let setup = WordPress.setup().await;
    let settings = json!({ "title": "Our bread", "categories": [4, 9] });
    let post = setup.browser().draft("Hi", &[&setup.channel]).await;
    let request = publish(&post, "Hi", None, &[&setup.channel]);
    setup.article_with(request, settings).await;
    assert_eq!(
        setup.error(&post, "failed").await,
        "A category of this post is not on the site any more. Choose the categories again."
    );
    assert_eq!(WordPress.published(&setup.fake), [""; 0]);

    // The draft is there, and gets the other categories.
    let request = publish(&post, "Hi", None, &[&setup.channel]);
    let settings = json!({ "title": "Our bread", "categories": [4] });
    setup.article_with(request, settings).await;
    setup.wait(&post, "published").await;
    assert_eq!(WordPress.count(&setup.fake), 1);
}

#[tokio::test]
async fn a_site_with_plain_permalinks_works_too() {
    let fake = Fake::start().await;
    fake.service().wordpress.is_plain = true;
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let channel = browser.connect_wordpress(&fake, PASSWORD).await;
    let _publisher = server.publisher();
    let post = browser.draft("Fresh bread", &[&channel]).await;
    let mut request = publish(&post, "Fresh bread", None, &[&channel]);
    let settings = WordPress.settings();
    let choice =
        json!({ "type": "save_settings", "post": post, "channel": channel, "settings": settings });
    browser.push(with_id(choice)).await;
    request["deliveries"][0]["settings"] = settings;
    browser.push(request).await;
    browser.wait(&post, &channel, "published").await;
    assert_eq!(WordPress.published(&fake), ["Our bread"]);
}

#[tokio::test]
async fn the_categories_of_a_site_can_be_chosen() {
    let setup = WordPress.setup().await;
    let browser = setup.browser();
    let look_up = async |channel: &str, tool: &str| {
        let path = format!("/api/channels/{channel}/lookup");
        let body = json!({ "tool": tool, "data": {} }).to_string();
        browser.send(Method::POST, &path, body).await
    };
    let mut found = look_up(&setup.channel, "categories").await;
    assert_eq!(
        json_body(&mut found).await["output"],
        json!([{ "id": 4, "name": "Bread & Rolls" }, { "id": 1, "name": "Uncategorized" }])
    );
    let response = look_up(&setup.channel, "tags").await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    setup
        .fake
        .next("GET /wp/v2/categories", WordPress.error(403, "No"));
    let response = look_up(&setup.channel, "categories").await;
    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(error(response).await, "WordPress refused this: No");
    let toots = browser.connect_mastodon(&setup.fake, KEY).await;
    let response = look_up(&toots, "categories").await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    browser.remove_account(&setup.channel).await;
    let response = look_up(&setup.channel, "categories").await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn no_login_of_an_article_ever_leaves_the_server_again() {
    let (log, _guard) = capture_log();
    tracing::info!("the log works");
    let compact = PASSWORD.replace(' ', "");
    let basic = base64::Engine::encode(
        &base64::prelude::BASE64_STANDARD,
        format!("bakery:{compact}"),
    );
    // WordPress writes HTML, and what is left without its tags can be the password again.
    let split = format!("{}<b></b>{}", &PASSWORD[..4], &PASSWORD[4..]);
    let secrets = [KEY, PASSWORD, &compact, &basic];
    for network in NETWORKS {
        let setup = network.setup().await;
        let browser = setup.browser();
        let mut answers = Vec::new();
        let form = match network {
            Devto => json!({ "network": "devto", "key": KEY }),
            WordPress => site(&setup.fake, PASSWORD),
        };
        // A server that repeats the login in its answers.
        let said = match network {
            Devto => KEY.to_owned(),
            WordPress => [PASSWORD, &compact, &basic, &split].join(", "),
        };
        let message = format!("Not this: {said}");
        for status in [200, 400, 401, 403, 429, 500] {
            setup.fake.next("GET /", network.error(status, &message));
            answers.push(browser.log_in(form.clone()).await);
            setup.fake.service().reactions.clear();
            let path = format!("/api/accounts/{}/refresh", setup.channel);
            setup.fake.next("GET /", network.error(status, &message));
            answers.push(browser.send(Method::POST, &path, Body::empty()).await);
            setup.fake.service().reactions.clear();
        }
        for status in [400, 500] {
            browser.log_in(form.clone()).await;
            let error = network.error(status, &message);
            setup.fake.next(network.draft(), error);
            let post = setup.article(network, "Fresh bread", None).await;
            let has_error = |delivery: &Value| !delivery["error"].is_null();
            browser.wait_until(&post, &setup.channel, has_error).await;
        }
        let accounts = "/api/accounts";
        answers.push(browser.send(Method::GET, accounts, Body::empty()).await);
        let pull = "/api/sync/pull?since=0";
        answers.push(browser.send(Method::GET, pull, Body::empty()).await);
        for mut answer in answers {
            let body = String::from_utf8(read_body(&mut answer).await.to_vec()).unwrap();
            for secret in secrets {
                assert!(!body.contains(secret), "{body}");
            }
        }
    }
    let log = String::from_utf8(lock(&log).clone()).unwrap();
    assert!(log.contains("the log works"));
    for secret in secrets {
        assert!(!log.contains(secret), "{log}");
    }
}
