declare module "*?worker&inline" {
  const InlineWorker: { new (): Worker };
  export default InlineWorker;
}

declare module "*?url&inline" {
  const url: string;
  export default url;
}
