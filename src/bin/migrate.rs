use anyhow::Result as AnyResult;
use fda_mumbai_tracker::config::database_url;
use fda_mumbai_tracker::db;
use fda_mumbai_tracker::logging;
use tracing::info;

#[tokio::main]
async fn main() -> AnyResult<()> {
    dotenvy::dotenv().ok();
    logging::init()?;
    let pool = db::pool(&database_url()?).await?;
    sqlx::migrate!("./migrations").run(&pool).await?;
    info!("migrations applied");
    Ok(())
}
