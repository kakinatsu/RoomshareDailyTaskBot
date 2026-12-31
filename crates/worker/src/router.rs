use crate::configuration::web_ui;
use crate::discord::interaction;
use crate::web;
use roomshare_presentation::record::WebUi;
use worker::*;

pub(crate) async fn respond(request: Request, env: Env, ctx: Context) -> Result<Response> {
    if request.path() == "/health" && request.method() == Method::Get {
        return Response::ok("roomshare tasks + accounting");
    }
    if request.path().starts_with("/api/") && web_ui(&env) == WebUi::Open {
        return web::respond(request, env).await;
    }
    if request.path() != "/interactions" || request.method() != Method::Post {
        return Response::error("Not found", 404);
    }
    interaction::respond(request, env, ctx).await
}
