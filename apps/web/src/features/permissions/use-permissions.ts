import type { Permission } from "@flux/contracts/permissions";

import { useQuery } from "@tanstack/react-query";
import { useCallback } from "react";

import { permissionListQueryOptions } from "./query-options";

export function usePermissions() {
  const { data } = useQuery(permissionListQueryOptions());

  const hasPermission = useCallback(
    (p: Permission | string) => (data?.items ?? []).includes(p),
    [data],
  );

  return { hasPermission };
}
