import { SearchParamsSchema } from "@flux/contracts";
import { useQuery } from "@tanstack/react-query";
import { createFileRoute, Link } from "@tanstack/react-router";
import * as Schema from "effect/Schema";
import { ChevronLeftIcon, ChevronRightIcon, SearchIcon } from "lucide-react";
import React from "react";

import { Badge } from "~/components/ui/badge";
import { Button, buttonVariants } from "~/components/ui/button";
import { ButtonGroup } from "~/components/ui/button-group";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "~/components/ui/card";
import { Input } from "~/components/ui/input";
import { Skeleton } from "~/components/ui/skeleton";
import { productListQueryOptions } from "~/features/products";
import { cn } from "~/lib/utils";

export const Route = createFileRoute("/_app/inventory/products/")({
  component: RouteComponent,
  validateSearch: Schema.toStandardSchemaV1(SearchParamsSchema),
});

function RouteComponent() {
  const navigate = Route.useNavigate();
  const searchParams = Route.useSearch();

  const { data, isLoading } = useQuery(productListQueryOptions(searchParams));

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

  return (
    <>
      <div className="grid items-center justify-center gap-4 border-b px-4 pb-4 md:grid md:grid-cols-4">
        <div className="flex items-center justify-center gap-2 md:justify-start">
          <Link
            to="/inventory/products/new"
            className={cn(
              buttonVariants({
                size: "sm",
              }),
            )}
          >
            New
          </Link>
          <div className="flex flex-col">Products</div>
        </div>
        <div className="col-span-1 md:col-span-2">
          <ButtonGroup className="w-full">
            <Input placeholder="Search..." />
            <Button variant="outline" aria-label="Search">
              <SearchIcon />
            </Button>
          </ButtonGroup>
        </div>
        <div className="flex justify-center md:justify-end">
          <ButtonGroup>
            <p className="text-md flex items-center px-2 select-none">
              {!isLoading && `${searchParams.page}/${totalPages}`}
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
      <section className="space-y-6 p-4">
        {isLoading ? (
          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
            {Array.from({ length: 20 }, (_, i) => `skeleton-${i + 1}`).map((id) => (
              <Card key={id}>
                <CardHeader>
                  <Skeleton className="h-6 w-3/4" />
                  <Skeleton className="h-5 w-1/2" />
                </CardHeader>
                <CardContent>
                  <Skeleton className="h-5 w-1/4" />
                </CardContent>
              </Card>
            ))}
          </div>
        ) : (
          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
            {data?.items.map((product) => {
              if (!product.name || !product.product) {
                return null;
              }

              const category = product.product.category;

              return (
                <Link
                  key={product.id}
                  to="/inventory/products/$id"
                  params={{ id: product.id }}
                  className="no-underline"
                >
                  <Card>
                    <CardHeader>
                      <div className="flex items-center space-x-2">
                        <CardTitle className="line-clamp-1">{`${product.product.name} ${product.name}`}</CardTitle>
                      </div>
                      <CardDescription>{product.sku}</CardDescription>
                    </CardHeader>
                    <CardContent>
                      <Badge
                        style={{
                          backgroundColor: category?.color ?? undefined,
                        }}
                        className="capitalize"
                      >
                        {category?.name}
                      </Badge>
                    </CardContent>
                  </Card>
                </Link>
              );
            })}
          </div>
        )}
      </section>
    </>
  );
}
