/** Text fields: a sign-in form, and a message that wraps. */
import { component, html, signal } from "@c9up/aurora/core";
import { run } from "../js/run.js";

const FIELD =
	"px-3 py-2 text-sm text-slate-900 bg-white border border-slate-300 rounded-md";

const value = (event: { target: { value: string } }) => event.target.value;

const Form = component(() => {
	const email = signal("");
	const password = signal("");
	const message = signal("");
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
		<p class="text-lg font-semibold">Sign in</p>
		<input class=${FIELD} type="email" placeholder="Email" maxlength="40" .value=${email}
			@input=${(e: never) => email(value(e))} @keydown=${enter} />
		<input class=${FIELD} type="password" placeholder="Password" .value=${password}
			@input=${(e: never) => password(value(e))} @keydown=${enter} />
		<textarea class=${FIELD} rows="4" placeholder="Message" .value=${message}
			@input=${(e: never) => message(value(e))}></textarea>
		<div class="px-4 py-2 bg-blue-600 rounded-md" @click=${send}>
			<p class="text-sm font-medium text-white">Send</p>
		</div>
		<div class="px-4 py-2 bg-slate-200 rounded-md" @click=${block}>
			<p class="text-sm font-medium">Block JS for 2 s</p>
		</div>
		<p class="text-sm text-slate-500">${sent}</p>
	</div>`;
});

run(Form);
