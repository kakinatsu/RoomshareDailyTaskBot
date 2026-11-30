import {fetch, scheduled, initSync} from './build/worker.js';
import wasm from './build/worker_bg.wasm';
initSync({module: wasm});
export default {fetch, scheduled};
