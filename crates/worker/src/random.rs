use roomshare_application::ids::{IdUnavailable, SessionId};
use worker::wasm_bindgen::{self, prelude::*};

#[wasm_bindgen(raw_module = "../random.mjs")]
extern "C" {
    #[wasm_bindgen(catch, js_name = randomBytes)]
    fn random_bytes(purpose: &str) -> Result<Vec<u8>, JsValue>;
}

pub(crate) fn session(purpose: &str) -> Result<SessionId, IdUnavailable> {
    let bytes = random_bytes(purpose).map_err(|_| IdUnavailable)?;
    let bytes = bytes.try_into().map_err(|_| IdUnavailable)?;
    Ok(SessionId::from_bytes(bytes))
}
