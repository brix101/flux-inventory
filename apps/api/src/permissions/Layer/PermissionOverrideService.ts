import { PermissionList } from "@flux/contracts";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Schema from "effect/Schema";

import { DatabaseService } from "../../database/Services/DatabaseService.ts";
import {
  PermissionOverrideService,
  type PermissionOverrideServiceShape,
} from "../Services/PermissionOverrideService.ts";

const makePermissionOverrideService = Effect.gen(function* () {
  const db = yield* DatabaseService;

  const list = Effect.fn("PermissionOverrideService.list")(function* () {
    return yield* db
      .use((client) =>
        client.query.permissions.findMany({
          columns: {
            id: true,
            userId: true,
            permission: true,
            granted: true,
          },
          orderBy: (table, { desc, asc }) => [desc(table.userId), asc(table.permission)],
        }),
      )
      .pipe(
        Effect.map((items) => ({ items })),
        Effect.flatMap(Schema.decodeUnknownEffect(PermissionList)),
        Effect.withSpan("PermissionOverrideService.list"),
        Effect.catchTags({
          DatabaseError: (error) => Effect.die(error),
          SchemaError: (error) => Effect.die(error),
        }),
      );
  });

  return {
    list,
  } satisfies PermissionOverrideServiceShape;
});

export const PermissionOverrideServiceLive = Layer.effect(
  PermissionOverrideService,
  makePermissionOverrideService,
);
