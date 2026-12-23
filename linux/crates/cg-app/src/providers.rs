//! `skyplane-desktop providers`: what is there and what is ready.

use crate::Failure;
use cg_providers::registry::Registry;

pub async fn run(registry: &Registry) -> Result<(), Failure> {
    let choice = registry.choose(None, None).await;
    let chosen = choice.provider.map(|provider| provider.capabilities().provider_id);
    for health in choice.healths {
        let mark = match (health.is_ready(), Some(&health.provider_id) == chosen.as_ref()) {
            (true, true) => "*",
            (true, false) => "+",
            (false, _) => "-",
        };
        println!("{mark} {:<24} {:<40} {}", health.provider_id, health.capabilities.default_model, health.reason);
    }
    println!("\n* used by default   + ready   - not ready");
    Ok(())
}
