import { type SearchParams } from "@flux/contracts";
import { queryOptions } from "@tanstack/react-query";

import { HttpApiService } from "~/lib/api-client";

export const purchaseOrderListQueryOptions = (params: SearchParams) =>
  queryOptions({
    queryKey: ["purchase-orders", params],
    queryFn: async () => HttpApiService.query("purchaseOrders", "list", { query: params }),
  });
