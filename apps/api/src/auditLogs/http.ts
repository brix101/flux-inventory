import { Api } from "@flux/contracts";
import { CurrentUser } from "@flux/contracts/middleware";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as HttpApiBuilder from "effect/unstable/httpapi/HttpApiBuilder";

import { AuditLogServiceLive } from "./Layer/AuditLogService.ts";
import { AuditLogService } from "./Services/AuditLogService.ts";

export const AuditLogHttpLive = HttpApiBuilder.group(
  Api,
  "auditLogs",
  Effect.fn(function* (handlers) {
    const services = yield* AuditLogService;

    return handlers.handle("list", ({ params, query }) =>
      CurrentUser.pipe(Effect.flatMap(() => services.list(params.entity, query.id))),
    );
  }),
).pipe(Layer.provide(AuditLogServiceLive));
