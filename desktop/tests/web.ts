/** orbit's web API conformance suite, in the desktop's Hermes over web.rs. */
import "../../src/hermes.js";
import { ServerEventStream } from "../../src/server.js";
import { run } from "../../tests/web/conformance.js";

declare const BASE: string;

// orbit's stand-in for EventSource, as conformance.test.ts has it.
Reflect.set(globalThis, "EventSource", ServerEventStream);
run(BASE).then((results) => console.log(`RESULTS ${JSON.stringify(results)}`));
