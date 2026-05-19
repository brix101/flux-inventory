import { AuditLogList } from "@flux/contracts";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Schema from "effect/Schema";

import { DatabaseService } from "../../database/Services/DatabaseService.ts";
import { AuditLogService, type AuditLogServiceShape } from "../Services/AuditLogService.ts";

const makeAuditLogService = Effect.gen(function* () {
  const db = yield* DatabaseService;

  const list = Effect.fn("AuditLogService.getByEntity")(function* (entity: string, id: string) {
    return yield* db
      .use((client) =>
        client.query.auditLogs.findMany({
          where(fields, { and, eq }) {
            return and(eq(fields.entityName, entity), eq(fields.entityId, id));
          },
          with: {
            user: true,
          },
          orderBy(fields, { desc }) {
            return desc(fields.createdAt);
          },
        }),
      )
      .pipe(
        Effect.flatMap(Schema.decodeUnknownEffect(AuditLogList)),
        Effect.withSpan("AuditLogService.getByEntity", { attributes: { entity, id } }),
        Effect.catchTags({
          DatabaseError: (error) => Effect.die(error),
          SchemaError: (error) => Effect.die(error),
        }),
      );
  });

  return {
    list,
  } satisfies AuditLogServiceShape;
});

export const AuditLogServiceLive = Layer.effect(AuditLogService, makeAuditLogService);
