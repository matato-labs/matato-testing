import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";

const usage = [
  "Usage: /matato-testing plan <request>",
  "/matato-testing describe (--all | --id ID) [--scenarios]",
  "/matato-testing describe --scenarios | --suites",
  "/matato-testing execute (--all | --id ID) [--origin ORIGIN | --local CONTAINER_ID] [--auth-origin ORIGIN] [--url URL] [--fixture ID] [--no-screenshots] [--verbose]",
].join("\n");

// Only literal arguments. Quote a whole value to include spaces; never evaluate a shell.
function literalArgs(input: string): string[] | undefined {
  const token = /\s*(?:"([^"]*)"|'([^']*)'|([^\s'"]+))(?=\s|$)/y;
  const args: string[] = [];
  while (token.lastIndex < input.length) {
    const match = token.exec(input);
    if (!match) return undefined;
    args.push(match[1] ?? match[2] ?? match[3]);
  }
  return args;
}

export default function (pi: ExtensionAPI) {
  pi.registerCommand("matato-testing", {
    description: "Draft, describe, or execute a MatatoTesting suite",
    handler: async (args, ctx) => {
      const show = (text: string) => {
        if (ctx.hasUI) ctx.ui.notify(text, "info");
        else console.log(text);
      };
      const [operation, input = ""] = args.trim().match(/^(\S+)\s*([\s\S]*)$/)?.slice(1) ?? [];
      if (operation === "plan" && input) {
        if (!ctx.isIdle()) {
          show("Wait for the current Pi turn to finish.");
          return;
        }
        if (!ctx.hasUI) {
          show("Use an interactive Pi session or RPC for planning.");
          return;
        }
        if (!pi.getCommands().some((command) => command.source === "skill" && command.name === "skill:matato-testing")) {
          show("The matato-testing skill is not available. Load the MatatoTesting Pi package.");
          return;
        }
        pi.sendUserMessage(`/skill:matato-testing ${args.trim()}`, { expandPromptTemplates: true });
        return;
      }
      if (operation !== "describe" && operation !== "execute") {
        show(usage);
        return;
      }
      const argv = literalArgs(input);
      if (!argv) {
        show(usage);
        return;
      }
      // Pass literal arguments directly to the CLI without a model.
      const result = await pi.exec("matato-testing", [operation, ...argv], { cwd: ctx.cwd });
      show([`MatatoTesting exit ${result.code}`, result.stdout.trimEnd(), result.stderr.trimEnd()].filter(Boolean).join("\n"));
    },
  });
}
