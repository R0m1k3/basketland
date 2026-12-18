// `hls.js/light` n'a pas de déclarations propres : mêmes types que `hls.js`.
declare module 'hls.js/light' {
  export * from 'hls.js';
  export { default } from 'hls.js';
}
