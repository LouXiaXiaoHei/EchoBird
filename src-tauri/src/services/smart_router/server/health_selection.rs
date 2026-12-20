// Router responsibility; behavior is covered by the server regression suite.
use super::{
    candidate_fingerprint, now_ms, AppState, Candidate, CandidateHealth, FailureClass, RouteMemory,
};
use sha2::Digest;
use sha2::Sha256;

pub(super) fn prioritized_candidates(
    state: &AppState,
    candidates: Vec<Candidate>,
) -> Vec<Candidate> {
    let Ok(memory) = state.route_memory.lock() else {
        return candidates;
    };
    let now = now_ms();
    candidates
        .into_iter()
        .filter(|candidate| !is_cooling_down(&memory, candidate, now))
        .collect()
}

/// 全冷却时仅对即将恢复（60 秒内）的候选兜底强制尝试；显式长 Retry-After
/// 或账户级鉴权/计费冷却仍然尊重冷却，避免绕过上游配额指令。
const LAST_RESORT_RECOVERY_WINDOW_MS: u64 = 60_000;

pub(super) fn soonest_recovering(state: &AppState, candidates: &[Candidate]) -> Option<Candidate> {
    let Ok(memory) = state.route_memory.lock() else {
        return None;
    };
    let now = now_ms();
    let recovery_at = |candidate: &Candidate| {
        let resource =
            candidate_health(&memory, candidate).and_then(|health| health.cooldown_until_ms);
        let account = applicable_account_health(&memory, candidate)
            .and_then(|health| health.cooldown_until_ms);
        match (resource, account) {
            (Some(resource), Some(account)) => Some(resource.max(account)),
            (resource, account) => resource.or(account),
        }
    };
    candidates
        .iter()
        .filter(|candidate| is_cooling_down(&memory, candidate, now))
        .filter(|candidate| {
            recovery_at(candidate)
                .is_some_and(|until| until.saturating_sub(now) <= LAST_RESORT_RECOVERY_WINDOW_MS)
        })
        .min_by_key(|candidate| recovery_at(candidate).unwrap_or(u64::MAX))
        .cloned()
        .or_else(|| {
            // A 403/401 on a plain API-key candidate carries no upstream
            // Retry-After and can be edge/WAF noise rather than a bad key.
            // Keeping it excluded for the full hour-long auth cooldown turned
            // one transient 403 into an hour of 503s with zero attempts.
            // Account-wide auth locks stay respected (they usually mean the
            // shared credential really is invalid).
            candidates
                .iter()
                .filter(|candidate| candidate_authentication_cooldown(&memory, candidate, now))
                .min_by_key(|candidate| recovery_at(candidate).unwrap_or(u64::MAX))
                .cloned()
        })
}

fn candidate_authentication_cooldown(
    memory: &RouteMemory,
    candidate: &Candidate,
    now: u64,
) -> bool {
    if memory
        .zen_refused_until
        .get(&candidate.internal_id)
        .is_some_and(|until| *until > now)
    {
        return false;
    }
    if applicable_account_health(memory, candidate)
        .and_then(|health| health.cooldown_until_ms)
        .is_some_and(|until| until > now)
    {
        return false;
    }
    candidate_health(memory, candidate).is_some_and(|health| {
        health.failure == Some(FailureClass::Authentication)
            && health.cooldown_until_ms.is_some_and(|until| until > now)
    })
}

pub(super) fn candidate_health<'a>(
    memory: &'a RouteMemory,
    candidate: &Candidate,
) -> Option<&'a CandidateHealth> {
    let resource = resource_key(candidate);
    memory
        .candidates
        .values()
        .filter(|health| {
            health
                .resource_key
                .as_deref()
                .map_or(health.fingerprint == candidate.fingerprint, |key| {
                    key == resource
                })
        })
        .max_by_key(|health| health.cooldown_until_ms)
}

pub(super) fn resource_key(candidate: &Candidate) -> String {
    if let Some(source) = &candidate.account_source {
        candidate_fingerprint(
            &candidate.model_id,
            "account://echobird",
            &serde_json::to_string(source).unwrap_or_default(),
        )
    } else {
        candidate_fingerprint(
            &candidate.model_id,
            candidate.base_url.trim_end_matches('/'),
            &candidate.api_key,
        )
    }
}

pub(super) fn account_is_cooling_down(
    memory: &RouteMemory,
    candidate: &Candidate,
    now: u64,
) -> bool {
    applicable_account_health(memory, candidate)
        .is_some_and(|health| health.cooldown_until_ms.is_some_and(|until| until > now))
}

pub(super) fn applicable_account_health<'a>(
    memory: &'a RouteMemory,
    candidate: &Candidate,
) -> Option<&'a CandidateHealth> {
    let health = account_health_key(candidate).and_then(|key| memory.accounts.get(&key))?;
    // Old quota records may cover the whole account. Only authentication is
    // reliable account-wide evidence; model quota failures stay on their resource.
    (health.failure == Some(FailureClass::Authentication)).then_some(health)
}

pub(super) fn account_health_key(candidate: &Candidate) -> Option<String> {
    candidate.account_source.as_ref().map(source_health_key)
}

pub(super) fn source_health_key(source: &crate::models::model::AccountSource) -> String {
    hex::encode(Sha256::digest(
        serde_json::to_vec(source).unwrap_or_default(),
    ))
}

pub(super) fn is_cooling_down(memory: &RouteMemory, candidate: &Candidate, now: u64) -> bool {
    candidate_health(memory, candidate)
        .and_then(|health| health.cooldown_until_ms)
        .is_some_and(|until| until > now)
        || account_is_cooling_down(memory, candidate, now)
}

pub(super) fn candidate_is_cooling_down(state: &AppState, candidate: &Candidate) -> bool {
    let Ok(memory) = state.route_memory.lock() else {
        return false;
    };
    is_cooling_down(&memory, candidate, now_ms())
}
