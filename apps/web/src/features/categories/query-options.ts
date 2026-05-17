import type { SearchParams } from "@flux/contracts";

import { queryOptions } from "@tanstack/react-query";

import { HttpApiService } from "~/lib/api-client";

export const categoryListQueryOptions = (params: SearchParams) =>
  queryOptions({
    queryKey: ["categories", params],
    queryFn: async () => HttpApiService.query("categories", "list", { query: params }),
  });
