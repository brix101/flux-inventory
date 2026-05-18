import { useSuspenseQuery } from "@tanstack/react-query";
import { createFileRoute, Link, notFound } from "@tanstack/react-router";
import { SearchIcon } from "lucide-react";

import { Button } from "~/components/ui/button";
import { ButtonGroup } from "~/components/ui/button-group";
import { Input } from "~/components/ui/input";
import { productByIdQueryOptions } from "~/features/products";

export const Route = createFileRoute("/_app/inventory/products/$id")({
  component: RouteComponent,
  loader: async ({ context: { queryClient }, params }) => {
    queryClient.ensureQueryData(productByIdQueryOptions(params.id));
  },
  // TODO: create a proper not found page
  notFoundComponent: () => <div>Product not found</div>,
});

function RouteComponent() {
  const { id } = Route.useParams();

  const productQuery = useSuspenseQuery(productByIdQueryOptions(id));
  const product = productQuery.data;

  if (!product) {
    throw notFound();
  }

  return (
    <>
      <div className="grid items-center justify-center gap-4 border-b px-4 pb-4 md:grid-cols-4">
        <div className="flex items-center gap-2">
          <Button size={"sm"} variant={"outline"} render={<Link to="/inventory/products/new" />}>
            New
          </Button>
          <div className="flex flex-col">
            <Link to="/inventory/products" className="text-primary text-sm hover:underline">
              Products
            </Link>
            <p className="line-clamp-1 min-w-0 text-xs">
              {`${product.product.name} ${product.name}`}
            </p>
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
    </>
  );
}
