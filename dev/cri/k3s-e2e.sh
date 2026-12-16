#!/bin/sh
# End-to-end checks on the k3s + podbag cluster that dev/cri/k3s.sh started: a Deployment
# behind a Service, logs, exec, attach, port forwarding, a Job, probes, a restart after a
# failure, an out-of-memory kill and image volumes. Runs as root, on the node.
#
# usage: sudo dev/cri/k3s-e2e.sh K3S
set -eu
k3s=${1:?usage: k3s-e2e.sh K3S}
k() { "$k3s" kubectl "$@"; }
# A long timeout: crictl's default (2 s) turns a slow answer on a busy runner into
# DeadlineExceeded.
crictl_() {
  crictl --config /dev/null -r unix:///run/podbag/cri.sock -i unix:///run/podbag/cri.sock \
    --timeout 60s "$@"
}
ns=pbg-e2e
check() {
  if ! echo "$2" | grep -q -- "$3"; then
    echo "FAIL: $1: expected '$3' in:"
    echo "$2"
    k -n $ns get pods -o wide || true
    k -n $ns describe pods | tail -60 || true
    exit 1
  fi
  echo "ok: $1"
}
cleanup() { k delete namespace $ns --wait=false >/dev/null 2>&1 || true; }
trap cleanup EXIT

# Left from an earlier run: gone first.
k delete namespace $ns --ignore-not-found --timeout=180s
k create namespace $ns
# Pods need the namespace's default service account, which comes a moment later.
i=0
until k -n $ns get serviceaccount default >/dev/null 2>&1; do
  i=$((i + 1)); [ $i -lt 60 ] || break; sleep 1
done
k -n $ns apply -f - <<'EOF'
apiVersion: apps/v1
kind: Deployment
metadata: {name: web}
spec:
  replicas: 2
  selector: {matchLabels: {app: web}}
  template:
    metadata: {labels: {app: web}}
    spec:
      containers:
      - name: nginx
        image: nginx:alpine
        ports: [{containerPort: 80}]
        readinessProbe: {httpGet: {path: /, port: 80}, periodSeconds: 2}
        livenessProbe: {exec: {command: [nginx, -t]}, periodSeconds: 5}
        resources: {limits: {memory: 64Mi, cpu: 500m}}
---
apiVersion: v1
kind: Service
metadata: {name: web}
spec:
  selector: {app: web}
  ports: [{port: 80, targetPort: 80}]
---
apiVersion: batch/v1
kind: Job
metadata: {name: once}
spec:
  backoffLimit: 0
  template:
    spec:
      restartPolicy: Never
      containers:
      - {name: job, image: busybox:1.36, command: [sh, -c, "echo job done"]}
---
apiVersion: v1
kind: Pod
metadata: {name: flaky}
spec:
  restartPolicy: OnFailure
  containers:
  - {name: flaky, image: busybox:1.36, command: [sh, -c, "echo try; sleep 1; exit 1"]}
---
apiVersion: v1
kind: Pod
metadata: {name: hungry}
spec:
  restartPolicy: Never
  containers:
  - name: hungry
    image: busybox:1.36
    command: [sh, -c, "sleep 1; head -c 200m /dev/zero | tail"]
    resources: {limits: {memory: 32Mi}}
---
apiVersion: v1
kind: Pod
metadata: {name: talker}
spec:
  containers:
  - name: talker
    image: busybox:1.36
    command: [sh, -c, "while true; do echo tick; sleep 1; done"]
---
apiVersion: v1
kind: Pod
metadata: {name: imgvol}
spec:
  containers:
  - name: reader
    image: busybox:1.36
    command: [sleep, "3600"]
    volumeMounts:
    - {name: alpine, mountPath: /img}
    - {name: alpine, mountPath: /etc-of-image, subPath: etc}
  volumes:
  - {name: alpine, image: {reference: "docker.io/library/alpine:3.20", pullPolicy: IfNotPresent}}
---
apiVersion: v1
kind: Pod
metadata: {name: imgvol-missing}
spec:
  containers:
  - {name: reader, image: busybox:1.36, command: [sleep, "3600"],
     volumeMounts: [{name: alpine, mountPath: /x, subPath: no-such-dir}]}
  volumes:
  - {name: alpine, image: {reference: "docker.io/library/alpine:3.20", pullPolicy: IfNotPresent}}
EOF

k -n $ns rollout status deploy/web --timeout=300s
k -n $ns wait --for='jsonpath={.status.readyReplicas}=2' deploy/web --timeout=120s
check "kubectl exec" "$(k -n $ns exec deploy/web -- nginx -v 2>&1)" 'nginx version'
check "kubectl exec with stdin" "$(echo from-stdin | k -n $ns exec -i deploy/web -- cat)" 'from-stdin'
k -n $ns wait --for=condition=complete job/once --timeout=180s
check "job logs" "$(k -n $ns logs job/once)" 'job done'
k -n $ns wait --for=condition=Ready pod/talker --timeout=180s
# A pod is ready before cluster DNS can answer: retry the lookup after CoreDNS is ready
# (a "bad address" right after the talker was ready, as in #416).
dns_diagnostics() {
  k -n kube-system get pods -o wide || true
  k -n kube-system logs -l k8s-app=kube-dns --tail=40 || true
  k -n kube-system get svc kube-dns -o wide || true
  k -n kube-system get endpoints kube-dns -o wide || true
  k -n $ns get pods -o wide || true
  timeout 10 "$k3s" kubectl -n "$ns" exec talker -- cat /etc/resolv.conf || true
}
if ! k -n kube-system rollout status deploy/coredns --timeout=300s; then
  echo "FAIL: coredns rollout did not complete"
  dns_diagnostics
  exit 1
fi
dns_deadline=$(($(date +%s) + 60))
dns_ok=0
dns=""
while :; do
  rem=$((dns_deadline - $(date +%s)))
  [ "$rem" -gt 0 ] || break
  [ "$rem" -gt 10 ] && call_timeout=10 || call_timeout=$rem
  if dns=$(timeout "$call_timeout" "$k3s" kubectl -n "$ns" exec talker -- nslookup "web.$ns.svc.cluster.local" 2>&1); then
    dns_ok=1
    break
  fi
  [ "$(date +%s)" -lt "$dns_deadline" ] || break
  sleep 1
done
if [ "$dns_ok" -ne 1 ]; then
  echo "FAIL: web.$ns.svc.cluster.local does not resolve from the talker pod:"
  echo "$dns"
  dns_diagnostics
  exit 1
fi
check "service by name, from a pod" \
  "$(k -n $ns exec talker -- wget -qO- http://web.$ns.svc.cluster.local/ 2>&1)" 'Welcome to nginx'
check "kubectl logs" "$(k -n $ns logs talker --tail=2)" 'tick'
check "kubectl attach" "$(timeout -s KILL 4 "$k3s" kubectl -n $ns attach talker 2>&1 || true)" 'tick'
k -n $ns port-forward svc/web 18081:80 >/tmp/pbg-e2e-pf.log 2>&1 &
pf=$!
sleep 3
check "kubectl port-forward" "$(wget -qO- http://127.0.0.1:18081/ 2>&1)" 'Welcome to nginx'
kill $pf
i=0
until [ "$(k -n $ns get pod flaky -o jsonpath='{.status.containerStatuses[0].restartCount}')" -ge 1 ] 2>/dev/null; do
  i=$((i + 1)); [ $i -lt 90 ] || break; sleep 1
done
check "restart after a failure" \
  "$(k -n $ns get pod flaky -o jsonpath='{.status.containerStatuses[0].restartCount}')" '^[1-9]'
i=0
until k -n $ns get pod hungry -o jsonpath='{.status.containerStatuses[0].state.terminated.reason}' | grep -q .; do
  i=$((i + 1)); [ $i -lt 90 ] || break; sleep 1
done
check "out of memory" \
  "$(k -n $ns get pod hungry -o jsonpath='{.status.containerStatuses[0].state.terminated.reason}')" 'OOMKilled'
check "probes keep it ready" "$(k -n $ns get pods -l app=web -o jsonpath='{.items[*].status.containerStatuses[0].ready}')" '^true true$'
k -n $ns wait --for=condition=Ready pod/imgvol --timeout=180s
check "image volume" "$(k -n $ns exec imgvol -- cat /img/etc/alpine-release)" '^3\.20'
check "image volume subPath" "$(k -n $ns exec imgvol -- cat /etc-of-image/alpine-release)" '^3\.20'
check "image volume is read-only" "$(k -n $ns exec imgvol -- sh -c 'touch /img/x 2>&1; true')" 'Read-only file system'
check "image volume is noexec" "$(k -n $ns exec imgvol -- sh -c '/img/bin/busybox true 2>&1; echo rc=$?')" 'rc=126'
check "image volume mount flags" "$(k -n $ns exec imgvol -- grep ' /img ' /proc/mounts)" 'ro,.*noexec'
missing_reason() {
  k -n $ns get pod imgvol-missing -o jsonpath='{.status.containerStatuses[0].state.waiting.reason}'
}
# The reason comes after a pull and a first try: wait up to 90 s, as for "out of memory".
i=0
until missing_reason | grep -q CreateContainerError; do
  i=$((i + 1)); [ $i -lt 90 ] || break; sleep 1
done
check "missing subPath" "$(missing_reason)" 'CreateContainerError'
check "image of a volume is kept" "$(crictl_ rmi docker.io/library/alpine:3.20 2>&1 || true)" 'uses it'
k -n $ns delete pod imgvol imgvol-missing --wait --timeout=120s
check "image of a volume is free after the pod" "$(crictl_ rmi docker.io/library/alpine:3.20 2>&1 && echo removed)" 'removed'
check "no image mount left on the host" "$(grep -c image-stage /proc/1/mountinfo || true)" '^0$'
echo "PASS"
