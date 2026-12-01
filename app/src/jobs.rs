use atoms_laravel::Client;
use laravel::{
    container::Inject,
    queue::{Queueable, job},
};
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListingArgs {
    game_id: String,
    status: String,
    expires_at: String,
}

#[derive(Queueable)]
pub struct UpdateGameListing {
    game_id: String,
    status: String,
    expires_at: String,
}

impl UpdateGameListing {
    pub fn from_args(args: ListingArgs) -> Self {
        Self {
            game_id: args.game_id,
            status: args.status,
            expires_at: args.expires_at,
        }
    }
}

#[job]
impl UpdateGameListing {
    async fn handle(self, client: Inject<Client>) -> laravel::Result<()> {
        let expiry = (!self.expires_at.is_empty()).then_some(self.expires_at);
        client
            .call::<()>(
                super::DIRECTORY,
                super::LOBBY,
                "updateStatus",
                json!([self.game_id, self.status, expiry]),
            )
            .await?;
        Ok(())
    }
}
