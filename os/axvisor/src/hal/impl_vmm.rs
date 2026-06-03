use std::os::arceos::modules::ax_task;

use axvisor_api::vmm::{InterruptVector, VCpuId, VCpuSet, VMId, VmmIf};
use core::sync::atomic::{AtomicUsize, Ordering};

use crate::{task::AsVCpuTask, vmm};

struct VmmImpl;

static VMM_INJECT_INTERRUPT_LOGS: AtomicUsize = AtomicUsize::new(0);

#[axvisor_api::api_impl]
impl VmmIf for VmmImpl {
    fn current_vm_id() -> usize {
        ax_task::current().as_vcpu_task().vm().id()
    }

    fn current_vcpu_id() -> usize {
        ax_task::current().as_vcpu_task().vcpu.id()
    }

    fn vcpu_num(vm_id: VMId) -> Option<usize> {
        vmm::with_vm(vm_id, |vm| vm.vcpu_num())
    }

    fn active_vcpus(_vm_id: VMId) -> Option<usize> {
        vmm::with_vm(_vm_id, |vm| {
            let mut active = 0usize;
            for vcpu in vm.vcpu_list() {
                active |= 1usize << vcpu.id();
            }
            active
        })
    }

    fn inject_interrupt(vm_id: VMId, vcpu_id: VCpuId, vector: InterruptVector) {
        if VMM_INJECT_INTERRUPT_LOGS.fetch_add(1, Ordering::Relaxed) < 16 {
            debug!("VMM inject interrupt: vm={vm_id}, vcpu={vcpu_id}, vector={vector}");
        }

        let current = ax_task::current();
        if let Some(task) = current.try_as_vcpu_task()
            && task.vm().id() == vm_id
            && task.vcpu.id() == vcpu_id
        {
            if let Err(err) = task.vcpu.inject_interrupt(vector as usize) {
                warn!("inject interrupt {vector} to VM[{vm_id}] VCpu[{vcpu_id}] failed: {err:?}");
            }
            return;
        }

        let _ = vmm::with_vm_and_vcpu(vm_id, vcpu_id, move |_, vcpu| {
            if let Err(err) = vcpu.inject_interrupt(vector as usize) {
                warn!("inject interrupt {vector} to VM[{vm_id}] VCpu[{vcpu_id}] failed: {err:?}");
            }
        });
        vmm::vcpus::notify_vcpu(vm_id, vcpu_id);
    }

    fn inject_interrupt_to_cpus(vm_id: VMId, vcpu_set: VCpuSet, vector: InterruptVector) {
        let _ = vmm::with_vm(vm_id, |vm| {
            for vcpu in vm.vcpu_list() {
                if vcpu_set.get(vcpu.id()) {
                    if VMM_INJECT_INTERRUPT_LOGS.fetch_add(1, Ordering::Relaxed) < 16 {
                        debug!(
                            "VMM inject interrupt to cpu set: vm={vm_id}, vcpu={}, vector={vector}",
                            vcpu.id()
                        );
                    }
                    if let Err(err) = vcpu.inject_interrupt(vector as usize) {
                        warn!(
                            "inject interrupt {vector} to VM[{vm_id}] VCpu[{}] failed: {err:?}",
                            vcpu.id()
                        );
                    }
                    vmm::vcpus::notify_vcpu(vm_id, vcpu.id());
                }
            }
        });
    }

    fn notify_vcpu_timer_expired(vm_id: VMId, vcpu_id: VCpuId) {
        vmm::vcpus::notify_vcpu(vm_id, vcpu_id);
    }
}
