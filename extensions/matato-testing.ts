import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";

const usage = "Usage: /matato-testing plan <request> or /matato-testing execute <id|*> [CLI options]";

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
    description: "Draft for human review or execute saved MatatoTesting suites",
    handler: async (args, ctx) => {
      const show = (text: string) => {
        if (ctx.hasUI) ctx.ui.notify(text, "info");
        else console.log(text);
      };
      if (!ctx.isIdle()) {
        show("Wait for the current Pi turn to finish.");
        return;
      }
      const [operation, input = ""] = args.trim().match(/^(\S+)\s*([\s\S]*)$/)?.slice(1) ?? [];
      if (operation === "plan" && input) {
        if (!ctx.hasUI) {
          show("Use an interactive Pi session or RPC for planning, or run matato-testing plan directly.");
          return;
        }
        if (!pi.getCommands().some((command) => command.source === "skill" && command.name === "skill:matato-testing")) {
          show("The matato-testing skill is not available. Load the MatatoTesting Pi package.");
          return;
        }
        pi.sendUserMessage(`/skill:matato-testing ${args.trim()}`, { expandPromptTemplates: true });
        return;
      }
      const argv = operation === "execute" ? literalArgs(input) : undefined;
      if (!argv?.length) {
        show(usage);
        return;
      }
      // No shell expansion. Only execute reaches the CLI; approval stays in its terminal review.
      const result = await pi.exec("matato-testing", ["execute", ...argv], { cwd: ctx.cwd });
      show([`MatatoTesting exit ${result.code}`, result.stdout.trimEnd(), result.stderr.trimEnd()].filter(Boolean).join("\n"));
    },
  });
}
