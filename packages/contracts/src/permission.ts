import * as Schema from "effect/Schema";

import { UserId } from "./baseSchemas.ts";

export const PermissionOverride = Schema.Struct({
  id: Schema.String,
  userId: UserId,
  permission: Schema.String,
  granted: Schema.Boolean,
});
export type PermissionOverride = typeof PermissionOverride.Type;

export const PermissionOverrideInput = Schema.Struct({
  userId: UserId,
  permission: Schema.String,
  granted: Schema.Boolean,
});
export type PermissionOverrideInput = typeof PermissionOverrideInput.Type;

export class PermissionList extends Schema.Class<PermissionList>("PermissionList")({
  items: Schema.Array(PermissionOverride),
}) {}

export class UserPermissionList extends Schema.Class<UserPermissionList>("UserPermissionList")({
  items: Schema.Array(Schema.String),
}) {}
