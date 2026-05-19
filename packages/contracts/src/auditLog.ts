import { Schema, SchemaTransformation } from "effect";

import { User } from "./auth.ts";
import { AuditLogId } from "./baseSchemas.ts";

export const AuditLogActionValues = ["INSERT", "UPDATE", "DELETE"] as const;

export const AuditLogAction = Schema.String.pipe(
  Schema.decodeTo(
    Schema.Literals(AuditLogActionValues),
    SchemaTransformation.transform({
      decode: (str) =>
        AuditLogActionValues.includes(str as (typeof AuditLogActionValues)[number])
          ? (str as (typeof AuditLogActionValues)[number])
          : "INSERT",
      encode: (role) => role,
    }),
  ),
);
export type AuditLogAction = typeof AuditLogAction.Type;

export class AuditLog extends Schema.Class<AuditLog>("AuditLog")({
  id: AuditLogId,
  action: AuditLogAction,
  createdAt: Schema.Date,
  oldValue: Schema.NullOr(Schema.Json),
  newValue: Schema.NullOr(Schema.Json),
  user: Schema.NullOr(User),
}) {}

export const AuditLogList = Schema.Array(AuditLog);
export type AuditLogList = typeof AuditLogList.Type;
