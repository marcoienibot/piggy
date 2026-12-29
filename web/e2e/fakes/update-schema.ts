import { writeFileSync } from "node:fs";
import { readFile } from "node:fs/promises";
import {
  buildClientSchema,
  type GraphQLNamedType,
  GraphQLObjectType,
  type GraphQLType,
  getIntrospectionQuery,
  getNamedType,
  type IntrospectionQuery,
  isInputObjectType,
  isInterfaceType,
  isObjectType,
  isSpecifiedScalarType,
  isUnionType,
  printType,
} from "graphql";

/**
 * Writes the part of Buffer's schema that Piggy can get in touch with to `buffer.graphql`. The fake
 * Buffer runs the documents of the server against it, so a wrong one fails the tests.
 *
 *     node e2e/fakes/update-schema.ts               asks Buffer, which needs no key for this
 *     node e2e/fakes/update-schema.ts schema.json   takes the answer from a file
 */
const USED = {
  Query: ["account", "channels", "post", "posts"],
  Mutation: ["createPost", "deletePost"],
};

const schema = buildClientSchema(await introspection(process.argv[2]));
const types = new Map<string, GraphQLNamedType>();
const roots = Object.entries(USED).map(([name, fields]) => {
  const { fields: all, ...config } = (schema.getType(name) as GraphQLObjectType).toConfig();
  const used = Object.entries(all).filter(([field]) => fields.includes(field));
  return new GraphQLObjectType({ ...config, fields: Object.fromEntries(used) });
});
roots.forEach(visit);

const printed = [...types.values()]
  .filter((type) => !isSpecifiedScalarType(type))
  .sort((a, b) => a.name.localeCompare(b.name))
  .map(printType);
const text = printed
  .join("\n\n")
  .replace(/^ *"""[\s\S]*?"""\n/gm, "")
  .replace(/\n\n(?= )/g, "\n");
const note = "# Written by update-schema.ts. A part of https://api.buffer.com\n\n";
writeFileSync(new URL("buffer.graphql", import.meta.url), `${note}${text}\n`);

async function introspection(file?: string): Promise<IntrospectionQuery> {
  if (file) {
    return JSON.parse(await readFile(file, "utf8")).data;
  }
  const response = await fetch("https://api.buffer.com", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ query: getIntrospectionQuery() }),
  });
  return ((await response.json()) as { data: IntrospectionQuery }).data;
}

/** Collects a type and everything that can be reached from it. */
function visit(wrapped: GraphQLType) {
  const type = getNamedType(wrapped);
  if (types.has(type.name)) {
    return;
  }
  types.set(type.name, type);
  if (isObjectType(type) || isInterfaceType(type)) {
    type.getInterfaces().forEach(visit);
    for (const { type: result, args } of Object.values(type.getFields())) {
      visit(result);
      for (const { type } of args) {
        visit(type);
      }
    }
  } else if (isInputObjectType(type)) {
    for (const { type: field } of Object.values(type.getFields())) {
      visit(field);
    }
  } else if (isUnionType(type)) {
    type.getTypes().forEach(visit);
  }
}
