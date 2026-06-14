import { queryOptions } from "@tanstack/react-query";

import { HttpApiService } from "~/lib/api-client";

export const permissionListQueryOptions = () =>
  queryOptions({
    queryKey: ["permissions"],
    queryFn: HttpApiService.query("users", "permissions", {}),
    staleTime: 10 * 60 * 1000,
  });
