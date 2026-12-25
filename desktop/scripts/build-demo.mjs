/**
 * Build the demo into one executable: its Tailwind classes into a style table
 * (`ream css:compile`), its JS into Hermes bytecode, both as `ream android:*`
 * does, then the Rust host around them. The form and the notes are other
 * apps, which the same executable runs from their files. `REAM` names the CLI when it is not
 * on the PATH.
 */
import { join } from "node:path";
import { app, executable, root, styles } from "./app.mjs";

const dist = join(root, "demo", "dist");
const file = (name) => join(dist, name);
const table = styles(join(root, "demo", "app.css"), dist);
for (const name of ["app", "form", "notes", "gallery", "keys", "windows"])
	await app(join(root, "demo", `${name}.ts`), file(`${name}.js`), table);
executable({
	ORBIT_APP: file("app.hbc"),
	ORBIT_ASSETS: join(root, "demo", "assets"),
	ORBIT_APP_ID: "com.c9up.orbit.demo",
});
