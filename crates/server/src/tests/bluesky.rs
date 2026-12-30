//! Bluesky with two accounts, as its docs and its code describe it. The app, the directory of accounts, the server
//! with their posts and the video service are all at one address here.

use std::collections::{BTreeMap, HashMap};

use axum::{
    body::Body,
    http::{HeaderMap, Method, Response},
};
use serde_json::{Value, json};

use super::fake::json_answer;

pub const PASSWORD: &str = "this-isse-cret-1234";
/// Another app password of the same account.
pub const NEW_PASSWORD: &str = "this-isse-cret-5678";
/// The app password of the other account.
pub const OTHER_PASSWORD: &str = "cafe-isse-cret-1234";
/// In every token, so that tests can look for it.
pub const TOKEN: &str = "token-that-nobody-may-see";
pub const BAKERY: &str = "did:plc:bakery";
pub const CAFE: &str = "did:plc:cafe";
const POST: &str = "app.bsky.feed.post";
/// Who can reply.
pub const REPLIES: &str = "app.bsky.feed.threadgate";
/// The most that this takes for an image, in bytes.
const MAX_IMAGE: usize = 2_000_000;

pub struct Bluesky {
    /// The app passwords that work, with their accounts.
    pub passwords: Vec<(&'static str, &'static str)>,
    /// The handles of the accounts.
    pub handles: Vec<(&'static str, &'static str)>,
    /// The server of the accounts cannot confirm their handles, so it does not know them.
    pub has_no_handles: bool,
    sessions: Vec<Session>,
    /// By their addresses.
    pub records: BTreeMap<String, Value>,
    /// The type and the content of each file, by its hash.
    pub files: HashMap<String, (String, Vec<u8>)>,
    /// How often a video is still not ready.
    pub processing: usize,
    /// Why the accounts are not active.
    pub status: Option<&'static str>,
    /// Where the directory says that the accounts are, if they are not here.
    pub home: Option<String>,
    /// Where the accounts were before. That server is still there.
    pub old_home: Option<String>,
}

struct Session {
    account: &'static str,
    access: String,
    /// It works once.
    refresh: Option<String>,
    is_over: bool,
}

impl Default for Bluesky {
    fn default() -> Self {
        let profile = json!({ "$type": "app.bsky.actor.profile", "displayName": "The Bakery" });
        let address = format!("at://{BAKERY}/app.bsky.actor.profile/self");
        Self {
            passwords: vec![
                (PASSWORD, BAKERY),
                (NEW_PASSWORD, BAKERY),
                (OTHER_PASSWORD, CAFE),
            ],
            handles: vec![("bakery.bsky.social", BAKERY), ("cafe.example.com", CAFE)],
            has_no_handles: false,
            sessions: Vec::new(),
            records: [(address, profile)].into(),
            files: HashMap::new(),
            processing: 0,
            status: None,
            home: None,
            old_home: None,
        }
    }
}

fn asked<'a>(query: &'a HashMap<String, String>, name: &str) -> &'a str {
    query.get(name).map(String::as_str).unwrap_or_default()
}

fn refusal(status: u16, name: &str, message: &str) -> Response<Body> {
    json_answer(status, &json!({ "error": name, "message": message }))
}

impl Bluesky {
    /// All access tokens stop to work. The server does not say so with 401.
    pub fn expire(&mut self) {
        for session in &mut self.sessions {
            session.is_over = true;
        }
    }

    /// Only the app password still works.
    pub fn forget_sessions(&mut self) {
        for session in &mut self.sessions {
            // They stay in the list, so that the next one gets another token.
            session.access.clear();
            session.refresh = None;
        }
    }

    /// The posts of all accounts, in the order of their keys.
    pub fn posts(&self) -> Vec<&Value> {
        let posts = self.records.iter();
        posts
            .filter_map(|(address, record)| address.contains(POST).then_some(record))
            .collect()
    }

    pub fn texts(&self) -> Vec<&str> {
        let posts = self.posts().into_iter();
        posts.map(|post| post["text"].as_str().unwrap()).collect()
    }

    pub fn answer(
        &mut self,
        token: Option<&str>,
        method: &Method,
        path: &str,
        query: &HashMap<String, String>,
        headers: &HeaderMap,
        body: &[u8],
    ) -> Response<Body> {
        let asked = |name| asked(query, name);
        let json: Value = serde_json::from_slice(body).unwrap_or_default();
        let call = path.trim_start_matches("/xrpc/");
        let host = headers["host"].to_str().unwrap();
        if call != path && self.old_home.as_deref() == Some(host) {
            return refusal(400, "InvalidRequest", "Could not find the account");
        }
        match (method.as_str(), call) {
            ("GET", "com.atproto.identity.resolveHandle") => {
                let mut handles = self.handles.iter();
                match handles.find(|(handle, _)| *handle == asked("handle")) {
                    Some((_, account)) => json_answer(200, &json!({ "did": account })),
                    None => refusal(400, "InvalidRequest", "Unable to resolve handle"),
                }
            }
            ("GET", did) if did.starts_with("/did:") => {
                let host = headers["host"].to_str().unwrap();
                self.document(did.trim_start_matches('/'), host)
            }
            ("POST", "com.atproto.server.createSession") => self.log_in(&json),
            ("POST", "com.atproto.server.refreshSession") => self.refresh(token),
            ("GET", "com.atproto.repo.getRecord") => {
                let (account, collection) = (asked("repo"), asked("collection"));
                let address = format!("at://{account}/{collection}/{}", asked("rkey"));
                match self.records.get(&address) {
                    Some(value) => json_answer(200, &json!({ "uri": address, "value": value })),
                    None => {
                        let message = format!("Could not locate record: {address}");
                        refusal(400, "RecordNotFound", &message)
                    }
                }
            }
            ("POST", "app.bsky.video.uploadVideo") => {
                let expected = format!("video-{TOKEN}-{}", asked("did"));
                if token != Some(&expected) {
                    return refusal(401, "AuthMissing", "This token is not for this service");
                }
                let status = self.video(body);
                json_answer(200, &status)
            }
            ("GET", "app.bsky.video.getJobStatus") => {
                assert_eq!(asked("jobId"), "job-1");
                let status = self.video(b"");
                json_answer(200, &json!({ "jobStatus": status }))
            }
            _ => self.answer_account(token, call, query, headers, body),
        }
    }

    /// What only an account gets.
    fn answer_account(
        &mut self,
        token: Option<&str>,
        call: &str,
        query: &HashMap<String, String>,
        headers: &HeaderMap,
        body: &[u8],
    ) -> Response<Body> {
        let asked = |name| asked(query, name);
        let Some(token) = token else {
            return refusal(401, "AuthMissing", "Authentication Required");
        };
        let mut sessions = self.sessions.iter();
        let account = match sessions.find(|session| session.access == token) {
            None => return refusal(400, "InvalidToken", "Token could not be verified"),
            Some(session) if session.is_over => {
                return refusal(400, "ExpiredToken", "Token has expired");
            }
            Some(session) => session.account,
        };
        match call {
            "com.atproto.server.getSession" => {
                let mut handles = self.handles.iter();
                let (handle, _) = handles.find(|(_, did)| *did == account).unwrap();
                let handle = match self.has_no_handles {
                    true => "handle.invalid",
                    false => handle,
                };
                let mut me = json!({ "did": account, "handle": handle, "active": true });
                if let Some(status) = self.status {
                    me["active"] = false.into();
                    me["status"] = status.into();
                }
                json_answer(200, &me)
            }
            "com.atproto.server.getServiceAuth" => {
                assert_eq!(asked("lxm"), "com.atproto.repo.uploadBlob");
                let host = headers["host"].to_str().unwrap().replace(':', "%3A");
                assert_eq!(asked("aud"), format!("did:web:{host}"));
                json_answer(200, &json!({ "token": format!("video-{TOKEN}-{account}") }))
            }
            "com.atproto.repo.uploadBlob" => {
                let mime = headers["content-type"].to_str().unwrap();
                json_answer(200, &json!({ "blob": self.store(mime, body) }))
            }
            "com.atproto.repo.applyWrites" => {
                self.write(account, &serde_json::from_slice(body).unwrap())
            }
            _ => refusal(501, "MethodNotImplemented", "Method Not Implemented"),
        }
    }

    fn document(&self, did: &str, host: &str) -> Response<Body> {
        let Some((handle, _)) = self.handles.iter().find(|(_, account)| *account == did) else {
            return refusal(404, "NotFound", "DID not registered");
        };
        let home = self
            .home
            .clone()
            .unwrap_or_else(|| format!("http://{host}"));
        let document = json!({
            "id": did, "alsoKnownAs": [format!("at://{handle}")],
            "service": [
                { "id": "#labels", "type": "AtprotoLabeler", "serviceEndpoint": { "uri": "x" } },
                { "id": "#atproto_pds", "type": "AtprotoPersonalDataServer", "serviceEndpoint": home },
            ],
        });
        json_answer(200, &document)
    }

    fn log_in(&mut self, form: &Value) -> Response<Body> {
        let is_it = |(handle, account): &&(&str, &str)| {
            let is_known = form["identifier"] == *handle && !self.has_no_handles;
            is_known || form["identifier"] == *account
        };
        let account = self.handles.iter().find(is_it);
        let account = account.map(|(_, account)| *account);
        let is_right = |(password, did): &&(&str, &str)| {
            form["password"] == *password && account == Some(*did)
        };
        match self.passwords.iter().find(is_right) {
            Some((_, account)) => self.session(account),
            None => refusal(
                401,
                "AuthenticationRequired",
                "Invalid identifier or password",
            ),
        }
    }

    fn refresh(&mut self, token: Option<&str>) -> Response<Body> {
        let mut sessions = self.sessions.iter_mut();
        let session = sessions.find(|session| session.refresh.as_deref() == token);
        match session.filter(|_| token.is_some()) {
            Some(session) => {
                session.refresh = None;
                let account = session.account;
                self.session(account)
            }
            None => refusal(400, "ExpiredToken", "Token has been revoked"),
        }
    }

    fn session(&mut self, account: &'static str) -> Response<Body> {
        let number = self.sessions.len();
        let session = Session {
            account,
            access: format!("access-{TOKEN}-{number}"),
            refresh: Some(format!("refresh-{TOKEN}-{number}")),
            is_over: false,
        };
        let answer = json!({
            "did": account, "accessJwt": session.access, "refreshJwt": session.refresh,
        });
        self.sessions.push(session);
        json_answer(200, &answer)
    }

    fn store(&mut self, mime: &str, body: &[u8]) -> Value {
        // Not a real one. It is only a link, and nothing depends on what is in it.
        let hash = format!("bafkrei{}", ["a", "b", "c", "d"][self.files.len() % 4]);
        self.files
            .insert(hash.clone(), (mime.into(), body.to_vec()));
        json!({ "$type": "blob", "ref": { "$link": hash }, "mimeType": mime, "size": body.len() })
    }

    fn video(&mut self, body: &[u8]) -> Value {
        if !body.is_empty() {
            self.files
                .insert("video".into(), ("video/mp4".into(), body.to_vec()));
        }
        if self.processing > 0 {
            self.processing -= 1;
            return json!({ "jobId": "job-1", "state": "JOB_STATE_ENCODING", "progress": 50 });
        }
        let (_, bytes) = self.files.remove("video").unwrap();
        let blob = self.store("video/mp4", &bytes);
        json!({ "jobId": "job-1", "state": "JOB_STATE_COMPLETED", "blob": blob })
    }

    /// All of them or none.
    pub fn write(&mut self, account: &str, body: &Value) -> Response<Body> {
        assert_eq!(body["repo"], account);
        let mut records = self.records.clone();
        let mut results = Vec::new();
        for write in body["writes"].as_array().unwrap() {
            let (action, collection) = (&write["$type"], write["collection"].as_str().unwrap());
            let key = write["rkey"].as_str().unwrap();
            assert_eq!(key.len(), 13);
            let address = format!("at://{account}/{collection}/{key}");
            let is_new = action == "com.atproto.repo.applyWrites#create";
            let result = format!("{}Result", action.as_str().unwrap());
            let before = if action == "com.atproto.repo.applyWrites#delete" {
                results.push(json!({ "$type": result }));
                records.remove(&address)
            } else {
                assert!(is_new || action == "com.atproto.repo.applyWrites#update");
                let record = &write["value"];
                assert_eq!(record["$type"], collection);
                if collection == POST
                    && let Some(problem) = self.problem(record)
                {
                    return problem;
                }
                results.push(json!({ "$type": result, "uri": address }));
                records.insert(address, record.clone())
            };
            if before.is_some() == is_new {
                // That is really all that the server says.
                return refusal(500, "InternalServerError", "Internal Server Error");
            }
        }
        self.records = records;
        json_answer(200, &json!({ "commit": {}, "results": results }))
    }

    fn problem(&self, post: &Value) -> Option<Response<Body>> {
        let text = post["text"].as_str().unwrap();
        for facet in post["facets"].as_array().into_iter().flatten() {
            let place = |name: &str| facet["index"][name].as_u64().unwrap() as usize;
            assert!(text.get(place("byteStart")..place("byteEnd")).is_some());
        }
        let embed = &post["embed"];
        let images = embed["images"].as_array().or(embed["items"].as_array());
        let images = images
            .into_iter()
            .flatten()
            .map(|image| (&image["image"], MAX_IMAGE));
        let video = embed.get("video").map(|video| (video, usize::MAX));
        for (blob, limit) in images.chain(video) {
            let hash = blob["ref"]["$link"].as_str().unwrap();
            match self.files.get(hash) {
                Some((_, bytes)) if bytes.len() <= limit => {}
                Some(_) => return Some(refusal(400, "BlobTooLarge", "This file is too large")),
                None => return Some(refusal(400, "BlobNotFound", "Could not find blob")),
            }
        }
        None
    }
}
