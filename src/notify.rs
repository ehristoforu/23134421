#[cfg(feature = "notify")]
pub fn send(summary: &str, body: &str) {
    if let Err(error) = notify_rust::Notification::new()
        .summary(summary)
        .body(body)
        .show()
    {
        eprintln!("ramster: notification failed: {error}");
    }
}

#[cfg(not(feature = "notify"))]
pub fn send(summary: &str, body: &str) {
    eprintln!("ramster: {summary}: {body}");
}
