/**
 * `@c9up/orbit` — aurora components as native views on a phone.
 *
 * The JS side keeps a tree of native nodes that aurora's signals patch; each
 * commit goes over JSI to a Rust host that lays it out (taffy), diffs it and
 * hands mount operations to the platform's views. Animations and scroll-driven
 * values run on the UI thread, without JS.
 *
 *   useHost(TurboModuleRegistry.getEnforcing("NativeOrbit"))
 *   mount(App(), { viewport: Dimensions.get("window") })
 *
 * Screens: `createStack(Home)` in the root, `useScreen().push(Detail, props)`
 * in a screen; the Android back button pops (see `@c9up/orbit/react-native`).
 */

export { colorToArgb } from "./color.js";
export {
	afterCommit,
	type MountOptions,
	type OrbitReport,
	type Root,
} from "./commit.js";

// Not `export * as errors from`: React Native's Babel preset (what Metro runs
// over node_modules) does not transform an export namespace, and the bundle fails.
import * as errors from "./errors.js";

export { NATIVE_MODULE_NAME, type OrbitHost, useHost } from "./host.js";
export type { KeyPress } from "./keys.js";
export {
	bindMotion,
	bindScrollY,
	MotionNode,
	type MotionStyle,
	MotionValue,
	type SpringOptions,
	type TimingOptions,
} from "./motion.js";
export type { FileDrag, MenuPress, MouseCrossing, WheelMove } from "./node.js";
/** What floats above the app: menus, popovers, dialogs. */
export {
	afterExit,
	type Box,
	boxOf,
	boxOfEach,
	type OverlayOptions,
	onPressOutside,
	overlay,
	type Place,
	reveal,
	revealEnd,
	type Scroll,
	scrollOf,
	scrollTo,
	textOf,
	watchBox,
	watchScroll,
	windowSize,
} from "./overlay.js";
/** The app's ream server, one connection for pages, comet and relay. */
export {
	type ConnectOptions,
	connectServer,
	type ServerConnection,
	type ServerEvent,
	ServerEventStream,
	type TokenStore,
} from "./server.js";
export {
	createStack,
	/** What the back button does: pop the innermost shown stack (false: nothing to pop). */
	goBack,
	type Navigator,
	type Screen,
	type ScreenComponent,
	type Stack,
	type StackOptions,
	useScreen,
} from "./stack.js";
export {
	colorScheme,
	type StyleTable,
	unknownClasses,
	useStyles,
} from "./styles.js";
export { type GestureEvent, mount } from "./template.js";
/** A standard UTF-8 `TextDecoder` where the engine has none (Hermes). */
export { installTextDecoder, StandardTextDecoder } from "./textDecoder.js";
/** A standard `URL` in place of the platform's, when it is not one (React Native's). */
export { installStandardUrl, StandardURL } from "./url.js";
export { errors };
