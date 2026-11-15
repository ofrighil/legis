use std::cmp::Reverse;

use jiff::Timestamp;
use legis_core::api::member;
use legis_core::http::ApiKey;
use legis_core::ids::BioguideId;
use legis_core::page::Page;
use log::debug;
use serde::Serialize;

use crate::client::Client;
use crate::error::Result;
use crate::model::{Bill, Member};

pub struct Legis {
    client: Client,
    api_key: ApiKey,
}

#[derive(Clone, Debug, Serialize)]
pub struct Cached<T> {
    pub value: T,
    pub as_of: Timestamp,
}

impl Legis {
    pub fn new(client: Client, api_key: ApiKey) -> Self {
        Self { client, api_key }
    }

    pub fn current_members(&mut self) -> Result<Cached<Vec<Member>>> {
        let list = member::List {
            current_member: true,
            page: Page::default(),
        };
        let pages = self.client.fetch_all(&self.api_key, &list)?;
        let members = pages
            .iter()
            .flat_map(|page| &page.value.members)
            .map(Member::from_list)
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(Cached {
            value: members,
            as_of: Timestamp::now(),
        })
    }

    pub fn member(&mut self, id: &BioguideId) -> Result<Cached<Member>> {
        let fetched = self.client.fetch(&self.api_key, &member::Get(id.clone()))?;
        Ok(Cached {
            value: Member::from_detail(&fetched.value.member)?,
            as_of: Timestamp::now(),
        })
    }

    pub fn recent_sponsored(&mut self, id: &BioguideId) -> Result<Cached<Vec<Bill>>> {
        let endpoint = member::SponsoredLegislation {
            id: id.clone(),
            page: Page::default(),
        };
        let fetched = self.client.fetch(&self.api_key, &endpoint)?;
        let items = &fetched.value.sponsored_legislation;
        let mut bills: Vec<Bill> = items
            .iter()
            .filter_map(|item| {
                let bill = Bill::from_sponsored(item);
                if bill.is_none() {
                    debug!("skipping non-bill sponsored item {}", item.url);
                }
                bill
            })
            .collect();
        debug!(
            "{id}: {} of {} sponsored items are bills",
            bills.len(),
            items.len()
        );
        bills.sort_by_key(|bill| Reverse(bill.introduced));
        Ok(Cached {
            value: bills,
            as_of: Timestamp::now(),
        })
    }
}
