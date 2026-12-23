/** Text fields: a sign-in form, and a message that wraps. */
import { component, html, signal } from "@c9up/aurora/core";
import { run } from "../js/run.js";

const FIELD =
	"px-3 py-2 text-sm text-slate-900 bg-white border border-slate-300 focus:border-blue-600 rounded-md";

const value = (event: { target: { value: string } }) => event.target.value;

const Form = component(() => {
	const email = signal("");
	const password = signal("");
	const message = signal("");
	const copy = signal(false);
	const sent = signal("Nothing sent yet");
	const send = () => {
		sent(`${email()} / ${password().length} characters / ${message()}`);
		message("");
	};
	const enter = (event: { key?: string }) => {
		if (event.key === "Enter") send();
	};
	const block = () => {
		const end = Date.now() + 2000;
		while (Date.now() < end);
	};
	return html`<div class="flex flex-col h-full p-4 gap-3 bg-slate-50">
		<h1 class="text-lg font-semibold">Sign in</h1>
		<label for="email" class="text-sm font-medium">Email</label>
		<input id="email" class=${FIELD} type="email" placeholder="you@example.com" maxlength="40" .value=${email}
			@input=${(e: never) => email(value(e))} @keydown=${enter} />
		<label for="password" class="text-sm font-medium">Password</label>
		<input id="password" class=${FIELD} type="password" .value=${password}
			@input=${(e: never) => password(value(e))} @keydown=${enter} />
		<label for="message" class="text-sm font-medium">Message</label>
		<textarea id="message" class=${FIELD} rows="4" .value=${message}
			@input=${(e: never) => message(value(e))}></textarea>
		<div role="checkbox" aria-checked=${() => String(copy())} class="flex items-center gap-2 rounded-sm" @click=${() => copy(!copy())}>
			<div class=${() => `size-4 border border-slate-400 rounded-sm ${copy() ? "bg-blue-600" : "bg-white"}`}></div>
			<p class="text-sm">Send me a copy</p>
		</div>
		<button class="px-4 py-2 bg-blue-600 hover:bg-blue-700 active:bg-blue-900 cursor-pointer disabled:cursor-not-allowed disabled:bg-slate-400 rounded-md" ?disabled=${() => email() === ""} @click=${send}>
			<p class="text-sm font-medium text-white">Send</p>
		</button>
		<button class="px-4 py-2 bg-slate-200 hover:bg-slate-300 rounded-md" @click=${block}>
			<p class="text-sm font-medium">Block JS for 2 s</p>
		</button>
		<div aria-live="polite"><p class="text-sm text-slate-500">${sent}</p></div>
	</div>`;
});

run(Form);
