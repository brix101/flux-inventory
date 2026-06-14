import { useSuspenseQuery } from "@tanstack/react-query";
import { createFileRoute, Link, notFound } from "@tanstack/react-router";
import { ArrowLeftIcon, SearchIcon } from "lucide-react";

import { ActivityLogs } from "~/components/activity-logs";
import { Button, buttonVariants } from "~/components/ui/button";
import { ButtonGroup } from "~/components/ui/button-group";
import { Card, CardContent, CardHeader, CardTitle } from "~/components/ui/card";
import {
  Empty,
  EmptyContent,
  EmptyDescription,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
} from "~/components/ui/empty";
import { Input } from "~/components/ui/input";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "~/components/ui/tabs";
import { auditLogListQueryOptions } from "~/features/audit-logs";
import { productByIdQueryOptions } from "~/features/products";
import { cn } from "~/lib/utils";

export const Route = createFileRoute("/_app/inventory/products/$id")({
  component: RouteComponent,
  loader: async ({ context: { queryClient }, params }) => {
    queryClient.ensureQueryData(productByIdQueryOptions(params.id));
    queryClient.ensureQueryData(auditLogListQueryOptions("product_variants", params.id));
  },
  notFoundComponent: NotFoundComponent,
});

function RouteComponent() {
  const { id } = Route.useParams();

  const productQuery = useSuspenseQuery(productByIdQueryOptions(id));
  const product = productQuery.data;

  if (!product) {
    throw notFound();
  }

  const productName = `${product.product.name} ${product.name}`;

  return (
    <>
      <div className="grid items-center justify-center gap-4 border-b px-4 pb-4 md:grid-cols-4">
        <div className="flex items-center gap-2">
          <Link
            to="/inventory/products/new"
            className={cn(
              buttonVariants({
                size: "sm",
                variant: "outline",
              }),
            )}
          >
            New
          </Link>
          <div className="flex flex-col">
            <Link to="/inventory/products" className="text-primary text-sm hover:underline">
              Products
            </Link>
            <p className="line-clamp-1 min-w-0 text-xs">{productName}</p>
          </div>
        </div>
        <div className="col-span-1 md:col-span-2">
          <ButtonGroup className="w-full">
            <Input placeholder="Search..." />
            <Button variant="outline" aria-label="Search">
              <SearchIcon />
            </Button>
          </ButtonGroup>
        </div>
        <div className=""></div>
      </div>
      <div className="grid gap-4 p-4 lg:grid-cols-3">
        <div className="col-span-1 lg:col-span-2">
          <Card className="h-full">
            <CardHeader>
              <CardTitle>{productName}</CardTitle>
            </CardHeader>
            <CardContent>
              <Tabs defaultValue="details" className="w-full">
                <TabsList>
                  <TabsTrigger value="details">Details</TabsTrigger>
                  <TabsTrigger value="variants">Variants</TabsTrigger>
                </TabsList>
                <TabsContent value="details">
                  <pre>{JSON.stringify(product, null, 2)}</pre>
                </TabsContent>
                <TabsContent value="variants">Variants</TabsContent>
              </Tabs>
            </CardContent>
          </Card>
        </div>
        <aside>
          <ActivityLogs name="product_variants" id={id} />
        </aside>
      </div>
    </>
  );
}

function NotFoundComponent() {
  return (
    <section className="flex h-full items-center justify-center p-4">
      <Empty>
        <EmptyHeader>
          <EmptyMedia variant="default">
            <SearchIcon className="size-8" />
          </EmptyMedia>
          <EmptyTitle>Product Not Found</EmptyTitle>
          <EmptyDescription>
            We could not find this product. It may have been removed or the link may be invalid.
          </EmptyDescription>
        </EmptyHeader>
        <EmptyContent className="flex-row justify-center gap-2">
          <Button render={<Link to="/inventory/products" />} nativeButton={false}>
            <ArrowLeftIcon />
            Back to Products
          </Button>
        </EmptyContent>
      </Empty>
    </section>
  );
}
