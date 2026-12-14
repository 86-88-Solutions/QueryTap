| group | workload | db | clients | variant | tps | avg ms | p50 ms | p95 ms | p99 ms | proxy cpu % | proxy peak MB | dropped |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| concurrency | tpcb-prepared | b10 | 1 | direct | 2707 | 0.369 | 0.34 | 0.50 | 0.72 | - | - | - |
| concurrency | select-prepared | b10 | 1 | direct | 17328 | 0.058 | 0.05 | 0.08 | 0.13 | - | - | - |
| concurrency | select-simple | b10 | 1 | direct | 14420 | 0.069 | 0.06 | 0.09 | 0.16 | - | - | - |
| concurrency | tpcb-prepared | b10 | 1 | params | 1506 | 0.664 | 0.62 | 0.87 | 1.19 | 41 | 6 | 0 |
| concurrency | select-prepared | b10 | 1 | params | 9395 | 0.106 | 0.10 | 0.15 | 0.27 | 38 | 5 | 0 |
| concurrency | select-simple | b10 | 1 | params | 9101 | 0.110 | 0.10 | 0.15 | 0.28 | 32 | 6 | 0 |
| concurrency | tpcb-prepared | b10 | 1 | resp | 1617 | 0.618 | 0.58 | 0.79 | 1.14 | 42 | 5 | 0 |
| concurrency | select-prepared | b10 | 1 | resp | 10472 | 0.095 | 0.09 | 0.13 | 0.21 | 40 | 5 | 0 |
| concurrency | select-simple | b10 | 1 | resp | 9176 | 0.109 | 0.10 | 0.15 | 0.27 | 33 | 5 | 0 |
| concurrency | tpcb-prepared | b10 | 10 | direct | 11437 | 0.874 | 0.79 | 1.64 | 2.28 | - | - | - |
| concurrency | select-prepared | b10 | 10 | direct | 88114 | 0.113 | 0.07 | 0.23 | 0.42 | - | - | - |
| concurrency | select-simple | b10 | 10 | direct | 63620 | 0.157 | 0.12 | 0.27 | 0.42 | - | - | - |
| concurrency | tpcb-prepared | b10 | 10 | params | 5316 | 1.881 | 1.73 | 2.98 | 4.31 | 115 | 6 | 0 |
| concurrency | select-prepared | b10 | 10 | params | 39544 | 0.253 | 0.21 | 0.42 | 0.76 | 112 | 6 | 0 |
| concurrency | select-simple | b10 | 10 | params | 34255 | 0.292 | 0.25 | 0.52 | 0.81 | 87 | 6 | 0 |
| concurrency | tpcb-prepared | b10 | 10 | resp | 5296 | 1.888 | 1.73 | 2.97 | 4.51 | 115 | 6 | 0 |
| concurrency | select-prepared | b10 | 10 | resp | 38626 | 0.259 | 0.22 | 0.43 | 0.72 | 119 | 7 | 0 |
| concurrency | select-simple | b10 | 10 | resp | 32999 | 0.303 | 0.26 | 0.54 | 0.85 | 91 | 6 | 0 |
| concurrency | tpcb-prepared | b10 | 50 | direct | 9303 | 5.375 | 3.74 | 15.12 | 26.07 | - | - | - |
| concurrency | select-prepared | b10 | 50 | direct | 75002 | 0.667 | 0.11 | 2.17 | 6.38 | - | - | - |
| concurrency | select-simple | b10 | 50 | direct | 43472 | 1.150 | 0.69 | 2.13 | 3.10 | - | - | - |
| concurrency | tpcb-prepared | b10 | 50 | params | 4717 | 10.600 | 8.15 | 24.82 | 41.83 | 92 | 7 | 0 |
| concurrency | select-prepared | b10 | 50 | params | 43634 | 1.146 | 1.05 | 1.81 | 2.42 | 111 | 7 | 0 |
| concurrency | select-simple | b10 | 50 | params | 35792 | 1.397 | 1.22 | 2.38 | 3.24 | 78 | 7 | 0 |
| concurrency | tpcb-prepared | b10 | 50 | resp | 4554 | 10.980 | 8.56 | 24.99 | 41.11 | 93 | 7 | 0 |
| concurrency | select-prepared | b10 | 50 | resp | 44817 | 1.116 | 1.02 | 1.77 | 2.49 | 120 | 7 | 0 |
| concurrency | select-simple | b10 | 50 | resp | 34664 | 1.442 | 1.30 | 2.37 | 3.21 | 84 | 7 | 0 |
| concurrency | tpcb-prepared | b10 | 200 | direct | 4655 | 42.967 | 20.30 | 154.55 | 299.39 | - | - | - |
| concurrency | select-prepared | b10 | 200 | direct | 59859 | 3.341 | 0.49 | 8.62 | 15.01 | - | - | - |
| concurrency | select-simple | b10 | 200 | direct | 38844 | 5.149 | 2.91 | 10.13 | 15.37 | - | - | - |
| concurrency | tpcb-prepared | b10 | 200 | params | 2992 | 66.836 | 28.75 | 244.55 | 472.38 | 59 | 11 | 0 |
| concurrency | select-prepared | b10 | 200 | params | 37984 | 5.265 | 4.78 | 8.23 | 10.30 | 92 | 11 | 0 |
| concurrency | select-simple | b10 | 200 | params | 29982 | 6.671 | 5.91 | 10.80 | 13.96 | 66 | 11 | 0 |
| concurrency | tpcb-prepared | b10 | 200 | resp | 3328 | 60.104 | 27.13 | 219.68 | 438.10 | 59 | 11 | 0 |
| concurrency | select-prepared | b10 | 200 | resp | 34544 | 5.790 | 5.33 | 8.90 | 11.01 | 100 | 14 | 0 |
| concurrency | select-simple | b10 | 200 | resp | 31865 | 6.276 | 5.59 | 10.18 | 13.10 | 73 | 11 | 0 |
| rate | select-prepared-5k | b10 | 10 | direct | 4990 | 0.276 | 0.25 | 0.43 | 1.09 | - | - | - |
| rate | tpcb-prepared-1k | b10 | 10 | direct | 989 | 0.909 | 0.85 | 1.33 | 2.18 | - | - | - |
| rate | select-prepared-5k | b10 | 10 | params | 5019 | 0.341 | 0.30 | 0.55 | 1.26 | 33 | 6 | 0 |
| rate | tpcb-prepared-1k | b10 | 10 | params | 988 | 1.550 | 1.37 | 2.17 | 5.91 | 42 | 6 | 0 |
| rate | select-prepared-5k | b10 | 10 | resp | 4973 | 0.334 | 0.28 | 0.54 | 1.52 | 32 | 6 | 0 |
| rate | tpcb-prepared-1k | b10 | 10 | resp | 1000 | 1.279 | 1.18 | 2.00 | 3.24 | 38 | 6 | 0 |
| variants | select-prepared | b10 | 10 | direct | 82931 | 0.121 | 0.07 | 0.26 | 0.48 | - | - | - |
| variants | tpcb-prepared | b10 | 10 | direct | 9818 | 1.019 | 0.93 | 1.91 | 2.56 | - | - | - |
| variants | select-prepared | b10 | 10 | direct-tls | 56242 | 0.178 | 0.10 | 0.42 | 0.91 | - | - | - |
| variants | tpcb-prepared | b10 | 10 | direct-tls | 7967 | 1.255 | 1.06 | 2.47 | 3.39 | - | - | - |
| variants | select-prepared | b10 | 10 | stmt | 35533 | 0.281 | 0.23 | 0.47 | 0.94 | 105 | 5 | 0 |
| variants | tpcb-prepared | b10 | 10 | stmt | 5044 | 1.982 | 1.83 | 3.18 | 4.68 | 103 | 4 | 0 |
| variants | select-prepared | b10 | 10 | params | 34957 | 0.286 | 0.24 | 0.47 | 0.78 | 112 | 6 | 0 |
| variants | tpcb-prepared | b10 | 10 | params | 4577 | 2.185 | 2.05 | 3.29 | 4.82 | 111 | 6 | 0 |
| variants | select-prepared | b10 | 10 | resp | 34097 | 0.293 | 0.25 | 0.49 | 0.77 | 118 | 7 | 0 |
| variants | tpcb-prepared | b10 | 10 | resp | 4316 | 2.317 | 2.17 | 3.48 | 5.00 | 115 | 6 | 0 |
| variants | select-prepared | b10 | 10 | resp-all | 32270 | 0.310 | 0.26 | 0.52 | 0.84 | 117 | 6 | 0 |
| variants | tpcb-prepared | b10 | 10 | resp-all | 4435 | 2.255 | 2.11 | 3.47 | 5.07 | 113 | 6 | 0 |
| variants | select-prepared | b10 | 10 | tls | 34545 | 0.289 | 0.24 | 0.49 | 0.90 | 104 | 7 | 0 |
| variants | tpcb-prepared | b10 | 10 | tls | 4152 | 2.409 | 2.24 | 3.74 | 5.22 | 105 | 7 | 0 |
| dbsize | select-prepared | b100 | 50 | direct | 59743 | 0.837 | 0.25 | 2.65 | 6.26 | - | - | - |
| dbsize | tpcb-prepared | b100 | 50 | direct | 9503 | 5.262 | 3.90 | 12.95 | 19.71 | - | - | - |
| dbsize | select-prepared | b100 | 50 | params | 33397 | 1.497 | 1.35 | 2.37 | 3.24 | 92 | 7 | 0 |
| dbsize | tpcb-prepared | b100 | 50 | params | 4916 | 10.171 | 9.63 | 13.75 | 16.57 | 106 | 7 | 0 |
| dbsize | select-prepared | b100 | 50 | resp | 31182 | 1.603 | 1.46 | 2.55 | 3.43 | 105 | 7 | 0 |
| dbsize | tpcb-prepared | b100 | 50 | resp | 4155 | 12.034 | 11.04 | 18.34 | 25.20 | 99 | 7 | 0 |
| dbsize | select-prepared | b500 | 50 | direct | 47477 | 1.053 | 0.52 | 2.73 | 4.39 | - | - | - |
| dbsize | tpcb-prepared | b500 | 50 | direct | 9206 | 5.431 | 4.02 | 13.17 | 20.84 | - | - | - |
| dbsize | select-prepared | b500 | 50 | params | 32311 | 1.547 | 1.37 | 2.56 | 3.60 | 80 | 7 | 0 |
| dbsize | tpcb-prepared | b500 | 50 | params | 5029 | 9.943 | 9.48 | 13.32 | 16.36 | 100 | 8 | 0 |
| dbsize | select-prepared | b500 | 50 | resp | 29226 | 1.711 | 1.53 | 2.83 | 4.01 | 89 | 7 | 0 |
| dbsize | tpcb-prepared | b500 | 50 | resp | 4672 | 10.703 | 10.22 | 14.57 | 17.33 | 100 | 7 | 0 |
| large | rows-1k | b10 | 4 | direct | 4220 | 0.948 | 0.85 | 1.68 | 2.21 | - | - | - |
| large | rows-100k | b10 | 4 | direct | 55 | 72.422 | 71.36 | 97.76 | 114.09 | - | - | - |
| large | value-1MB | b10 | 4 | direct | 564 | 7.095 | 6.63 | 9.20 | 11.28 | - | - | - |
| large | value-16MB | b10 | 4 | direct | 34 | 119.096 | 116.04 | 135.62 | 147.51 | - | - | - |
| large | rows-1k | b10 | 4 | stmt | 2512 | 1.592 | 1.45 | 2.61 | 3.32 | 46 | 5 | 0 |
| large | rows-100k | b10 | 4 | stmt | 45 | 89.827 | 89.52 | 111.13 | 126.71 | 45 | 5 | 0 |
| large | value-1MB | b10 | 4 | stmt | 396 | 10.093 | 9.73 | 14.20 | 16.73 | 36 | 5 | 0 |
| large | value-16MB | b10 | 4 | stmt | 28 | 143.891 | 142.51 | 167.19 | 183.35 | 32 | 5 | 0 |
| large | rows-1k | b10 | 4 | params | 2652 | 1.508 | 1.36 | 2.51 | 3.28 | 48 | 6 | 0 |
| large | rows-100k | b10 | 4 | params | 42 | 94.477 | 94.18 | 123.86 | 142.57 | 44 | 6 | 0 |
| large | value-1MB | b10 | 4 | params | 394 | 10.154 | 9.65 | 14.82 | 17.30 | 35 | 6 | 0 |
| large | value-16MB | b10 | 4 | params | 27 | 150.390 | 150.53 | 171.60 | 187.29 | 31 | 6 | 0 |
| large | rows-1k | b10 | 4 | resp | 2072 | 1.931 | 1.80 | 3.19 | 4.15 | 104 | 8 | 0 |
| large | rows-100k | b10 | 4 | resp | 37 | 108.876 | 107.87 | 140.87 | 163.09 | 112 | 8 | 0 |
| large | value-1MB | b10 | 4 | resp | 385 | 10.377 | 9.88 | 15.17 | 18.50 | 35 | 6 | 0 |
| large | value-16MB | b10 | 4 | resp | 26 | 153.258 | 153.02 | 179.16 | 189.07 | 30 | 6 | 0 |
| large | rows-1k | b10 | 4 | resp-all | 2213 | 1.807 | 1.63 | 3.19 | 4.41 | 103 | 8 | 0 |

## querytapd, 2026-12-14

`GROUPS_="server churn slow soak" bench/run.sh` on the same 4 vCPU machine, PostgreSQL 17 in Docker, REPEAT=3. Gate result from `bench/gate.py`:

| check | target | result | pass |
|---|---|---|---|
| Throughput, 10 clients | >= 90% of the desktop engine | 89% (22160 / 24876 tps) | NO |
| Throughput, 50 clients | >= 90% of the desktop engine | 96% (32337 / 33630 tps) | yes |
| p99 at 5,000/s | <= +1 ms over direct | +0.72 ms (1.25 vs 0.53) | yes |
| No lost captures at 5,000/s | 0 dropped | 0 dropped | yes |
| Soak at 2,000/s | < 50 MB growth, 0 dropped | 0 MB growth, 0 dropped | yes |
| One slow event client | <= 5% tps, slow one lags, others don't | 6.1% tps lost, lagged fast/server 0/1, 0/1, 0/1 | NO |
| Connection churn | >= 70% of direct | 92% (189 / 205 per s) | yes |

Two checks missed by a small margin in this run. An earlier run of the same code passed the throughput checks at 105% and 94%, so runs on this shared machine vary by about 10%. Rows:

| group | workload | db | clients | variant | tps | avg ms | p50 ms | p95 ms | p99 ms | proxy cpu % | proxy peak MB | dropped | lagged fast/server | rss growth MB |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| server | select-prepared | b10 | 10 | core | 24135 | 0.414 | 0.37 | 0.68 | 0.95 | 131 | 38 | 31946 | 0/0 | - |
| server | select-prepared | b10 | 10 | server | 21288 | 0.470 | 0.41 | 0.81 | 1.66 | 134 | 42 | 8738 | 0/0 | - |
| server | select-prepared | b10 | 10 | core | 24876 | 0.402 | 0.36 | 0.66 | 0.95 | 134 | 38 | 19284 | 0/0 | - |
| server | select-prepared | b10 | 10 | server | 22160 | 0.451 | 0.40 | 0.76 | 1.54 | 135 | 42 | 23845 | 0/0 | - |
| server | select-prepared | b10 | 10 | core | 26072 | 0.384 | 0.34 | 0.62 | 0.90 | 130 | 38 | 47577 | 0/0 | - |
| server | select-prepared | b10 | 10 | server | 22280 | 0.449 | 0.39 | 0.77 | 1.47 | 136 | 42 | 29738 | 0/0 | - |
| server | select-prepared | b10 | 50 | core | 35885 | 1.393 | 1.24 | 2.48 | 3.59 | 110 | 39 | 232268 | 0/0 | - |
| server | select-prepared | b10 | 50 | server | 30101 | 1.661 | 1.49 | 2.99 | 4.30 | 109 | 42 | 203867 | 0/0 | - |
| server | select-prepared | b10 | 50 | core | 30890 | 1.619 | 1.48 | 2.75 | 3.69 | 111 | 39 | 188441 | 0/0 | - |
| server | select-prepared | b10 | 50 | server | 32606 | 1.533 | 1.36 | 2.83 | 4.09 | 111 | 42 | 224838 | 0/0 | - |
| server | select-prepared | b10 | 50 | core | 33630 | 1.487 | 1.35 | 2.56 | 3.53 | 115 | 39 | 193070 | 0/0 | - |
| server | select-prepared | b10 | 50 | server | 32337 | 1.546 | 1.41 | 2.69 | 3.67 | 116 | 43 | 205930 | 0/0 | - |
| server | select-prepared-5k | b10 | 10 | direct | 4991 | 0.252 | 0.24 | 0.37 | 0.53 | - | - | - | - | - |
| server | select-prepared-5k | b10 | 10 | server | 4997 | 0.491 | 0.43 | 0.87 | 1.25 | 114 | 32 | 0 | 0/0 | - |
| churn | select-connect | b10 | 10 | direct | 205 | 48.865 | 22.72 | 45.35 | 51.19 | - | - | - | - | - |
| churn | select-connect | b10 | 10 | server | 189 | 52.845 | 24.21 | 49.18 | 56.12 | 16 | 21 | 0 | 0/0 | - |
| slow | select-prepared | b10 | 10 | server | 24049 | 0.416 | 0.36 | 0.70 | 1.39 | 133 | 42 | 50943 | 0/0 | - |
| slow | select-prepared | b10 | 10 | server-slow | 24614 | 0.406 | 0.35 | 0.69 | 1.36 | 135 | 45 | 50668 | 0/1 | - |
| slow | select-prepared | b10 | 10 | server | 23380 | 0.428 | 0.37 | 0.77 | 1.34 | 139 | 41 | 9236 | 0/0 | - |
| slow | select-prepared | b10 | 10 | server-slow | 22543 | 0.444 | 0.38 | 0.80 | 1.53 | 134 | 105 | 34550 | 0/1 | - |
| slow | select-prepared | b10 | 10 | server | 24000 | 0.417 | 0.36 | 0.72 | 1.39 | 138 | 41 | 27452 | 0/0 | - |
| slow | select-prepared | b10 | 10 | server-slow | 20974 | 0.477 | 0.42 | 0.80 | 1.62 | 134 | 91 | 24540 | 0/1 | - |
| soak | select-prepared-2k | b10 | 10 | server | 1999 | 0.426 | 0.39 | 0.69 | 1.02 | 67 | 32 | 0 | 0/0 | 0 |
