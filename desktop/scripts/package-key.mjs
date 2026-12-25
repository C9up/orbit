/** Make the key that signs an app's updates: `package-key.mjs FILE`. */
import { newKey } from "./package/updates.mjs";

const [path] = process.argv.slice(2);
if (!path) throw new Error("usage: package-key.mjs FILE");
console.log(`"updatesKey": "${newKey(path)}"

${path} signs the app's updates. Keep it out of the repository, and keep a copy:
without it, the apps already installed can no longer be updated.`);
