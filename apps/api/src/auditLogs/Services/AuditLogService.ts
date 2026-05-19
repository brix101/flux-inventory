import { AuditLogList } from "@flux/contracts";
import * as Context from "effect/Context";
import * as Effect from "effect/Effect";

export interface AuditLogServiceShape {
  readonly list: (entity: string, id: string) => Effect.Effect<AuditLogList>;
}

export class AuditLogService extends Context.Service<AuditLogService, AuditLogServiceShape>()(
  "@flux/api/auditLogs/Services/AuditLogService",
) {}
