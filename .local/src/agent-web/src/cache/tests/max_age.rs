//! A cache `never_older_than`: what a kept read past its age does.

use super::*;

#[tokio::test(start_paused = true)]
async fn a_read_past_its_max_age_is_waited_on_and_a_younger_one_answers() {
    const MAX: Duration = Duration::from_secs(100);
    let c: ReadCache<u32, 30> = ReadCache::new("test").never_older_than(MAX);
    let reads = counter();
    assert_eq!(*c.get((), count(&reads, 1)).await.unwrap(), 1);
    // Stale by its TTL and younger than the bound: answered at once, refreshed behind.
    tokio::time::advance(MAX - Duration::from_secs(1)).await;
    assert_eq!(*c.get((), count(&reads, 2)).await.unwrap(), 1);
    settle().await;
    // At the bound the kept read answers nothing, in `kept_only` too.
    tokio::time::advance(MAX).await;
    assert_eq!(*kept_only(c.get((), count(&reads, 3))).await.unwrap(), 3);
    assert_eq!(reads.load(Ordering::SeqCst), 3);
    // A failed fresh read is the caller's error, not the old answer.
    tokio::time::advance(MAX).await;
    assert!(c.get((), count(&reads, 0)).await.is_err());
}

#[tokio::test(start_paused = true)]
async fn a_refresh_started_before_a_waited_read_does_not_overwrite_it() {
    const MAX: Duration = Duration::from_secs(100);
    let c: ReadCache<u32, 30> = ReadCache::new("test").never_older_than(MAX);
    let reads = counter();
    c.get((), count(&reads, 1)).await.unwrap();
    tokio::time::advance(MAX - Duration::from_secs(1)).await;
    let gate = Arc::new(Notify::new());
    let held = gate.clone();
    let slow = async move {
        held.notified().await;
        Ok::<u32, String>(2)
    };
    assert_eq!(*c.get((), slow).await.unwrap(), 1);
    settle().await; // the refresh has started
    tokio::time::advance(Duration::from_secs(2)).await;
    assert_eq!(*c.get((), count(&reads, 3)).await.unwrap(), 3);
    gate.notify_one();
    settle().await;
    assert_eq!(*c.get((), count(&reads, 4)).await.unwrap(), 3);
}
