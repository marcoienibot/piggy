use serde::Deserialize;
#[cfg(target_arch = "wasm32")]
use tsify::Tsify;

use crate::Service;

/// What a channel tells about its account.
#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(target_arch = "wasm32", derive(Tsify))]
pub struct Account {
    pub service: Service,
    /// What the service calls the platform.
    pub platform: String,
    pub name: String,
    #[cfg_attr(target_arch = "wasm32", tsify(type = "string | null"))]
    pub handle: Option<String>,
}

/// The groups of channels that seem to publish to the same account in different ways, by their places in the list.
pub fn same_accounts(channels: &[Account]) -> Vec<Vec<usize>> {
    let accounts: Vec<String> = channels.iter().map(Account::address).collect();
    // Not every service says on which server of Mastodon an account is. Then it can be any one with that name.
    let can_be = |account: &str, other: &str| {
        let rest = account.strip_prefix(other);
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('@'))
    };
    let mut groups = Vec::new();
    for (index, account) in accounts.iter().enumerate() {
        let is_known = accounts[..index].contains(account);
        let is_vague = accounts
            .iter()
            .any(|other| other != account && can_be(other, account));
        if is_known || is_vague {
            continue;
        }
        let same = (0..channels.len()).filter(|other| can_be(account, &accounts[*other]));
        let same: Vec<usize> = same.collect();
        let service = |index: usize| channels[index].service;
        if same.iter().any(|other| service(*other) != service(same[0])) {
            groups.push(same);
        }
    }
    groups
}

impl Account {
    /// The same for every service, such as `x/acme`.
    fn address(&self) -> String {
        let platform = match self.platform.as_str() {
            "twitter" => "x",
            "googlebusiness" => "gmb",
            "linkedin-page" => "linkedin",
            "instagram-standalone" => "instagram",
            other => other,
        };
        let account = self.handle.as_ref().unwrap_or(&self.name);
        let account = account.strip_prefix('@').unwrap_or(account);
        format!("{platform}/{}", account.to_lowercase())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(service: Service, platform: &str, handle: &str) -> Account {
        Account {
            service,
            platform: platform.into(),
            name: "Acme".into(),
            handle: Some(handle.into()),
        }
    }

    /// The names of the channels in each group, in the order of the alphabet.
    fn pairs(channels: &[(&'static str, Account)]) -> Vec<Vec<&'static str>> {
        let (names, accounts): (Vec<_>, Vec<_>) = channels.iter().cloned().unzip();
        let mut groups: Vec<Vec<_>> = same_accounts(&accounts)
            .into_iter()
            .map(|group| group.into_iter().map(|index| names[index]).collect())
            .collect();
        groups.iter_mut().for_each(|group| group.sort());
        groups.sort();
        groups
    }

    #[test]
    fn services_have_their_own_names_for_a_platform() {
        let nameless = Account {
            handle: None,
            ..on(Service::Postiz, "x", "")
        };
        let channels = [
            on(Service::Buffer, "twitter", "acme"),
            on(Service::Postiz, "linkedin-page", "Acme"),
            on(Service::Buffer, "linkedin", "@acme"),
            // Without a handle, the name has to do.
            nameless,
            // The same one twice in one service is no news.
            on(Service::Buffer, "facebook", "acme"),
            on(Service::Buffer, "facebook", "acme"),
        ];
        assert_eq!(same_accounts(&channels), [[0, 3], [1, 2]]);
    }

    #[test]
    fn mastodon_accounts_can_only_be_the_same_if_their_servers_can_be() {
        let mastodon = |service, handle| on(service, "mastodon", handle);
        let one = ("one", mastodon(Service::Direct, "acme@one.example"));
        let two = ("two", mastodon(Service::Direct, "Acme@two.example"));
        let other = ("other", mastodon(Service::Direct, "acme.inc@one.example"));
        let two_in_buffer = ("buffer", mastodon(Service::Buffer, "@acme@two.example"));
        // Buffer does not say on which server it is.
        let unclear = ("unclear", mastodon(Service::Buffer, "acme"));
        let unclear_too = ("unclear too", mastodon(Service::Postiz, "acme"));
        let pairs = |channels: &[&(&'static str, Account)]| {
            pairs(&channels.iter().copied().cloned().collect::<Vec<_>>())
        };

        assert!(pairs(&[&one, &two, &other]).is_empty());
        assert!(pairs(&[&one, &two_in_buffer]).is_empty());
        assert_eq!(pairs(&[&two, &two_in_buffer]), [["buffer", "two"]]);
        assert!(pairs(&[&unclear, &other]).is_empty());
        assert_eq!(
            pairs(&[&unclear, &unclear_too, &one]),
            [["one", "unclear", "unclear too"]]
        );
        for order in [
            [&one, &two, &unclear],
            [&one, &unclear, &two],
            [&two, &one, &unclear],
            [&two, &unclear, &one],
            [&unclear, &one, &two],
            [&unclear, &two, &one],
        ] {
            let [a, b, c] = order;
            assert_eq!(
                pairs(&[a, b, c, &other]),
                [["one", "unclear"], ["two", "unclear"]]
            );
        }
    }
}
