use fda_mumbai_tracker::logging;

#[test]
fn duplicate_init_preserves_the_original_cause() -> anyhow::Result<()> {
    logging::init()?;
    let Err(error) = logging::init() else {
        anyhow::bail!("second initialization succeeded");
    };
    assert_eq!(
        format!("{error:#}").matches("initialize logging").count(),
        1
    );
    assert!(
        error.is::<tracing_subscriber::util::TryInitError>(),
        "missing tracing error: {error:#}"
    );
    Ok(())
}
