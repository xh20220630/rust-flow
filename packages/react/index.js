"use client";

import { createElement, forwardRef, useEffect, useImperativeHandle, useRef } from "react";
import { bindCanvas } from "rust-canvas-engine/binding";

export const RustCanvas = forwardRef(function RustCanvas(props, ref) {
  const host = useRef(null);
  const binding = useRef(null);
  const latest = useRef(props);
  const { renderer, interactive, padding, fitView, ariaLabel, nodes, edges, style, className, id } =
    props;

  useImperativeHandle(ref, () => ({ getFlow: () => binding.current?.getFlow() }), []);
  useEffect(() => {
    latest.current = props;
  });
  useEffect(() => {
    const mounted = bindCanvas(host.current, latest.current, {
      onReady: (flow) => latest.current.onReady?.(flow),
      onNodesChange: (next) => latest.current.onNodesChange?.(next),
      onEdgesChange: (next) => latest.current.onEdgesChange?.(next),
      onNodeMove: (id, position) => latest.current.onNodeMove?.(id, position),
      onSelectionChange: (id) => latest.current.onSelectionChange?.(id),
      onError: (error) => (latest.current.onError ?? console.error)(error),
    });
    binding.current = mounted;
    return () => {
      binding.current = null;
      mounted.destroy();
    };
  }, [renderer, interactive, padding, fitView, ariaLabel]);

  useEffect(() => binding.current?.update(nodes, edges), [nodes, edges]);
  return createElement("div", {
    ref: host,
    id,
    className,
    style: { width: "100%", height: "100%", ...style },
  });
});
