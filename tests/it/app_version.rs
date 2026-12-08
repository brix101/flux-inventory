use crate::support::two_companies;
use laravel::testing::prelude::*;
use serde_json::json;

fn assert_shares_the_app_version(page: &laravel::inertia::AssertablePage) {
    assert_eq!(page.prop("app"), Some(&json!({ "version": env!("CARGO_PKG_VERSION") })));
}

#[laravel::test]
async fn guest_and_signed_in_pages_share_the_app_version(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;

    for path in ["/login", "/forgot-password"] {
        let response = app.get(path).await;
        assert_shares_the_app_version(&response.assert_ok().assert_inertia());
    }

    let response = app.get("/alpha/dashboard").acting_as(&s.alpha_user).await;
    assert_shares_the_app_version(&response.assert_ok().assert_inertia());

    let response = app.get("/alpha/no-such-page").acting_as(&s.alpha_user).await;
    assert_shares_the_app_version(response.assert_not_found().assert_inertia().component("Error"));

    Ok(())
}
