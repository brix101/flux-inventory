import { useAtomSet } from "@effect/atom-react";
import { Category, CategorySearchParamsSchema } from "@flux/contracts";
import { useQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { useReactTable, getCoreRowModel } from "@tanstack/react-table";
import * as Schema from "effect/Schema";
import { ChevronLeftIcon, ChevronRightIcon, SearchIcon } from "lucide-react";
import React from "react";

import { DataTable } from "~/components/data-table/data-table";
import { DataTableSkeleton } from "~/components/data-table/data-table-skeleton";
import { Button } from "~/components/ui/button";
import { ButtonGroup } from "~/components/ui/button-group";
import { Input } from "~/components/ui/input";
import { Spinner } from "~/components/ui/spinner";
import {
  categoryListQueryOptions,
  categorySheetAtom,
  NewCategorySheet,
} from "~/features/categories";

import { categoryColumns } from "./-components/categories-columns";

export const Route = createFileRoute("/_app/inventory/categories")({
  component: RouteComponent,
  validateSearch: Schema.toStandardSchemaV1(CategorySearchParamsSchema),
});

function RouteComponent() {
  const navigate = Route.useNavigate();
  const searchParams = Route.useSearch();

  const setSheetOpen = useAtomSet(categorySheetAtom);

  const { data, isLoading } = useQuery(categoryListQueryOptions(searchParams));

  const { previousPage, nextPage, totalPages } = React.useMemo(() => {
    if (!data?.meta) {
      return { previousPage: null, nextPage: null, totalPages: 0 };
    }

    return {
      previousPage: data.meta.previousPage,
      nextPage: data.meta.nextPage,
      totalPages: data.meta.totalPages,
    };
  }, [data?.meta]);

  function handlePreviousPage() {
    if (previousPage) {
      navigate({ search: { page: previousPage } });
    }
  }

  function handleNextPage() {
    if (nextPage) {
      navigate({ search: { page: nextPage } });
    }
  }

  const table = useReactTable({
    data: (data?.items || []) as Category[],
    columns: categoryColumns,
    getCoreRowModel: getCoreRowModel(),
  });

  return (
    <>
      <div className="grid items-center justify-center gap-4 border-b px-4 pb-4 md:grid md:grid-cols-3">
        <div className="flex items-center justify-center gap-2 md:justify-start">
          <Button size="sm" onClick={() => setSheetOpen(true)}>
            New
          </Button>
          <NewCategorySheet />
          <div className="flex flex-col">Categories</div>
        </div>
        <div>
          <ButtonGroup className="w-full">
            <Input placeholder="Search..." />
            <Button variant="outline" aria-label="Search">
              <SearchIcon />
            </Button>
          </ButtonGroup>
        </div>
        <div className="flex justify-center md:justify-end">
          <ButtonGroup className="items-center">
            <p className="text-md flex items-center px-2 select-none">
              {isLoading ? <Spinner /> : `${searchParams.page}/${totalPages}`}
            </p>
            <Button size="icon" disabled={!previousPage} onClick={handlePreviousPage}>
              <ChevronLeftIcon />
            </Button>
            <Button size="icon" disabled={!nextPage} onClick={handleNextPage}>
              <ChevronRightIcon />
            </Button>
          </ButtonGroup>
        </div>
      </div>
      <section className="p-4">
        {isLoading ? (
          <DataTableSkeleton table={table} />
        ) : (
          <DataTable table={table} className="h-full"></DataTable>
        )}
      </section>
    </>
  );
}
