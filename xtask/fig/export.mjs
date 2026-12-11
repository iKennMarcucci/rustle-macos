import path from "node:path";
import process from "node:process";
import { pathToFileURL } from "node:url";

const EXCLUDED = new Set(["aws", "az", "gcloud"]);
const TEMPLATES = new Set(["filepaths", "folders", "history"]);

/**
 * Returns a value when it is a non-empty string.
 * @param {unknown} value - Any spec field.
 * @returns {string | undefined} The string, or undefined.
 */
const text = (value) => (typeof value === "string" && value.length > 0 ? value : undefined);

/**
 * Turns a string or a list of strings into a list of strings.
 * @param {unknown} value - A spec `name` or `template` field.
 * @returns {string[]} The strings it holds.
 */
const strings = (value) => (Array.isArray(value) ? value : [value]).filter((item) => text(item) !== undefined);

/**
 * Turns a missing, single or listed spec field into a list of objects.
 * @param {unknown} value - A spec field such as `args` or `subcommands`.
 * @returns {object[]} The objects it holds.
 */
const objects = (value) => (Array.isArray(value) ? value : value === undefined ? [] : [value]).filter((item) => item !== null && typeof item === "object");

/**
 * Returns a spec priority when it is a number between 0 and 100.
 * @param {unknown} value - The `priority` field.
 * @returns {number | undefined} The rounded priority, or undefined.
 */
const priority = (value) => (typeof value === "number" && value >= 0 && value <= 100 ? Math.round(value) : undefined);

/**
 * Keeps the static templates of a field.
 * @param {unknown} value - A `template` field.
 * @returns {string[]} Known template names.
 */
const templates = (value) => strings(value).filter((name) => TEMPLATES.has(name));

/**
 * Converts a static suggestion.
 * @param {unknown} item - A string or a suggestion object.
 * @returns {object | undefined} The kept fields, or undefined when it has no name.
 */
const suggestion = (item) => {
  const source = typeof item === "string" ? { name: item } : item;
  if (source === null || typeof source !== "object") return undefined;
  const names = strings(source.name);
  if (names.length === 0) return undefined;
  return { names, description: text(source.description), insert: text(source.insertValue), priority: priority(source.priority), hidden: source.hidden === true || undefined };
};

/**
 * Converts a generator to its static parts.
 * @param {object} source - A Fig generator.
 * @returns {object | undefined} Script, split, templates and whether it post-processes, or undefined when nothing static is left.
 */
const generator = (source) => {
  const script = Array.isArray(source.script) && source.script.every((part) => typeof part === "string") ? source.script : typeof source.script === "string" ? ["/bin/sh", "-c", source.script] : undefined;
  const kept = { script, split: text(source.splitOn), templates: templates(source.template), post: typeof source.postProcess === "function" || undefined };
  return script !== undefined || kept.templates.length > 0 ? kept : undefined;
};

/**
 * Converts an argument.
 * @param {object} source - A Fig arg.
 * @returns {object} The kept fields.
 */
const argument = (source) => ({
  name: text(source.name),
  description: text(source.description),
  optional: source.isOptional === true || undefined,
  variadic: source.isVariadic === true || undefined,
  command: source.isCommand === true || undefined,
  breaks: source.optionsCanBreakVariadicArg === false ? false : undefined,
  load: text(source.loadSpec),
  templates: templates(source.template),
  suggestions: (Array.isArray(source.suggestions) ? source.suggestions : []).map(suggestion).filter(Boolean),
  generators: objects(source.generators).map(generator).filter(Boolean),
});

/**
 * Converts an option.
 * @param {object} source - A Fig option.
 * @returns {object | undefined} The kept fields, or undefined when it has no name.
 */
const option = (source) => {
  const names = strings(source.name);
  if (names.length === 0) return undefined;
  const separator = source.requiresSeparator === true || source.requiresEquals === true ? "=" : text(source.requiresSeparator);
  return {
    names,
    description: text(source.description),
    args: objects(source.args).map(argument),
    persistent: source.isPersistent === true || undefined,
    repeatable: source.isRepeatable === true || typeof source.isRepeatable === "number" || undefined,
    required: source.isRequired === true || undefined,
    separator,
    hidden: source.hidden === true || undefined,
    priority: priority(source.priority),
    insert: text(source.insertValue),
  };
};

/**
 * Converts a command or subcommand, skipping any that is already being converted.
 * @param {object} source - A Fig spec or subcommand.
 * @param {Set<object>} active - Objects on the current path, to break cycles.
 * @returns {object | undefined} The kept fields, or undefined when it has no name or loops.
 */
const command = (source, active) => {
  const names = strings(source.name);
  if (names.length === 0 || active.has(source)) return undefined;
  active.add(source);
  const directives = source.parserDirectives !== null && typeof source.parserDirectives === "object" ? source.parserDirectives : {};
  const converted = {
    names,
    description: text(source.description),
    subcommands: objects(source.subcommands).map((child) => command(child, active)).filter(Boolean),
    options: objects(source.options).map(option).filter(Boolean),
    args: objects(source.args).map(argument),
    load: text(source.loadSpec),
    posix: directives.flagsArePosixNoncompliant === true || undefined,
    options_first: directives.optionsMustPrecedeArguments === true || undefined,
    hidden: source.hidden === true || undefined,
    priority: priority(source.priority),
    insert: text(source.insertValue),
    additional: (Array.isArray(source.additionalSuggestions) ? source.additionalSuggestions : []).map(suggestion).filter(Boolean),
  };
  active.delete(source);
  return converted;
};

/**
 * Collects the `loadSpec` targets that name other spec files.
 * @param {object} spec - A converted spec.
 * @param {Set<string>} found - Collected targets.
 */
const targets = (spec, found) => {
  const visit = (node) => {
    if (node.load !== undefined) found.add(node.load);
    for (const child of node.subcommands ?? []) visit(child);
    for (const arg of [...(node.args ?? []), ...(node.options ?? []).flatMap((item) => item.args)]) {
      if (arg.load !== undefined) found.add(arg.load);
    }
  };
  visit(spec);
};

/**
 * Prints every spec reachable from the package index as one JSON line each, and skipped ones on stderr.
 * @param {string} build - The package's `build` folder.
 */
const main = async (build) => {
  const index = await import(pathToFileURL(path.join(build, "index.js")).href);
  const versioned = new Set(index.diffVersionedCompletions ?? []);
  const queue = index.default.filter((name) => !EXCLUDED.has(name.split("/")[0]) && !versioned.has(name));
  const seen = new Set(queue);
  while (queue.length > 0) {
    const key = queue.shift();
    let loaded;
    try {
      loaded = await import(pathToFileURL(path.join(build, `${key}.js`)).href);
    } catch (error) {
      process.stderr.write(`skip ${key}: ${error.code ?? error.message}\n`);
      continue;
    }
    const source = loaded.default;
    if (source === null || typeof source !== "object") {
      process.stderr.write(`skip ${key}: not a static spec\n`);
      continue;
    }
    const spec = command(source, new Set());
    if (spec === undefined) {
      process.stderr.write(`skip ${key}: no name\n`);
      continue;
    }
    const found = new Set();
    targets(spec, found);
    for (const target of found) {
      if (!seen.has(target) && !EXCLUDED.has(target.split("/")[0]) && !versioned.has(target)) {
        seen.add(target);
        queue.push(target);
      }
    }
    process.stdout.write(`${JSON.stringify({ key, spec })}\n`);
  }
};

await main(path.resolve(process.argv[2]));
