use crate::discord::interaction;
use worker::*;

pub(crate) async fn respond(request: Request, env: Env, ctx: Context) -> Result<Response> {
    if request.path() == "/health" && request.method() == Method::Get {
        return Response::ok("roomshare tasks + accounting");
    }
    if request.path() != "/interactions" || request.method() != Method::Post {
        return Response::error("Not found", 404);
    }
    interaction::respond(request, env, ctx).await
}
